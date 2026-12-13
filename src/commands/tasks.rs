//! `bureau tasks`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{Local, NaiveDate};

use crate::cli::{Filter, TasksArgs};
use crate::commands::files::Files;
use crate::commands::paths::{DOSSIERS_DIR, ENTRIES_DIR};
use crate::commands::selection::{self, Request};
use crate::commands::sources;
use crate::git;
use crate::output;
use crate::style::{self, Palette};
use crate::tasks::{
    Ages, Outline, Position, STALE_DAYS, Scope, Section, SourceKind, Stale, StaleStats,
};

/// How a section announces itself.
const SECTION_RULE: &str = "===";

/// What a run prints when no section has anything in it.
const NOTHING_ACTIONABLE: &str = "No actionable tasks";

/// What a stale run prints when no section has anything in it.
const NOTHING_STALE: &str = "No stale tasks";

/// The blame function a run uses, handed in so a test can decide the ages.
///
/// The real one is [`git::blame_dates`]. A dossier that cannot be blamed is
/// left without ages and therefore without markers; one bad note never fails
/// the run.
type Blame<'a> = dyn Fn(&Path) -> Result<Vec<Option<NaiveDate>>> + 'a;

/// Everything one run needs besides the notes themselves.
///
/// The arguments would otherwise thread seven values through every rendering
/// function; grouping them keeps the call sites readable and makes the two
/// entry points into the renderer (`render_all`, `render_one`) small.
#[derive(Clone, Copy)]
struct RenderContext<'a> {
    root: &'a Path,
    scope: Scope,
    quickfix: bool,
    palette: Palette,
    today: NaiveDate,
    dirty: Option<&'a HashSet<String>>,
    blame: &'a Blame<'a>,
}

/// List the tasks in every open dossier and entry, as a tree.
///
/// # Errors
///
/// Fails when the repository root cannot be found, or when a filter matches
/// nothing or is cancelled at the picker. A note that cannot be read is
/// skipped with a warning rather than failing the run. Nothing is written
/// either way: this command only reports.
pub fn run(args: &TasksArgs) -> Result<()> {
    let root = git::toplevel()?;
    let today = Local::now().date_naive();
    let blame = |path: &Path| git::blame_dates(&root, path);
    let listing = run_in(
        &root,
        args,
        style::for_stdout(),
        today,
        &blame,
        selection::pick,
    )?;

    // The quickfix view prints nothing when there is nothing to list, so a pipe
    // never carries a line that is not a location. The tree view's empty state
    // is a line of its own and still prints. The listing is assembled line by
    // line without a final line ending, so the one the command prints is added
    // here.
    if listing.is_empty() {
        return Ok(());
    }

    output::stdout(&format!("{listing}\n"))
}

/// The rest of `run`, with the repository root, the colours, the day, the
/// blame function and the picker handed in, so a test can drive it without a
/// git checkout, a terminal or an environment.
///
/// The picker is only consulted for `--filter` and `--menu`, which are also
/// the only ways to leave the entries out of a run.
fn run_in(
    root: &Path,
    args: &TasksArgs,
    palette: Palette,
    today: NaiveDate,
    blame: &Blame<'_>,
    picker: impl Fn(&[PathBuf]) -> Result<PathBuf>,
) -> Result<String> {
    let request = Request {
        pattern: args.filter.as_ref().and_then(Filter::pattern),
        menu: args.menu,
    };
    let scope = if args.listing.stale {
        Scope::Stale
    } else if args.listing.all {
        Scope::All
    } else {
        Scope::Actions
    };
    let dirty = dirty_notes(root);
    let mut files = Files::new();
    let context = RenderContext {
        root,
        scope,
        quickfix: args.quickfix,
        palette,
        today,
        dirty: dirty.as_ref(),
        blame,
    };

    let selected = if request.menu || args.filter.is_some() {
        // `read_dossiers` rather than the raw listing: the picker should offer
        // dossiers in the same order, and with the same sealed ones dropped,
        // as the unfiltered listing and `worklog` do.
        Some(selection::select(
            &sources::read_dossiers(&mut files, root)?,
            request,
            picker,
        )?)
    } else {
        None
    };

    if let Some(dossier) = selected {
        render_one(&mut files, &dossier, &context)
    } else {
        let entries = read_entries(&mut files, root)?;
        let dossiers = sources::read_dossiers(&mut files, root)?;

        render_all(&mut files, &entries, &dossiers, &context)
    }
}

/// The notes with uncommitted changes, when git can tell us.
///
/// `None` means the run should not blame anything: there is no `HEAD`, or the
/// status could not be read. The latter is worth a warning; an unborn
/// repository is simply a run with no dossier history yet.
fn dirty_notes(root: &Path) -> Option<HashSet<String>> {
    match git::has_head(root) {
        Ok(true) => match git::dirty_names(root, &[DOSSIERS_DIR]) {
            Ok(names) => Some(names),
            Err(error) => {
                eprintln!(
                    "{}",
                    style::for_stderr().warning_line(format_args!(
                        "could not read uncommitted changes: {error:#}"
                    ))
                );
                None
            }
        },
        _ => None,
    }
}

/// Every source, rendered into the sections it has something for.
///
/// The dossiers arrive already sorted, most recently modified first, from
/// [`sources::read_dossiers`]: it is the same order `worklog` and the picker
/// use, and the sealed ones have already been dropped from the list. The
/// stale view sorts them by their oldest stale task instead.
fn render_all(
    files: &mut Files,
    entries: &[Entry],
    dossiers: &[PathBuf],
    context: &RenderContext<'_>,
) -> Result<String> {
    let RenderContext {
        root,
        scope,
        quickfix,
        palette,
        today,
        dirty,
        blame,
    } = *context;

    // Read and parse every source once, then draw each section from the same
    // trees: rendering section by section would read and parse a dossier once
    // per section.
    let entry_notes: Vec<Note> = entries
        .iter()
        .map(|entry| {
            Ok(Note::read(
                files,
                &entry.path,
                &entry.heading,
                SourceKind::Entry,
                palette,
            )?
            .with_uniform(entry.date))
        })
        .collect::<Result<_>>()?;
    let mut dossier_notes: Vec<Note> = dossiers
        .iter()
        .map(|dossier| dossier_note(files, root, dossier, palette, dirty, blame))
        .collect::<Result<_>>()?;

    if scope == Scope::Stale {
        dossier_notes.sort_by(|left, right| {
            let left_stats = left.staleness(today);
            let right_stats = right.staleness(today);

            // Oldest first, then the larger backlog, then the stable name.
            right_stats
                .oldest
                .cmp(&left_stats.oldest)
                .then_with(|| right_stats.count.cmp(&left_stats.count))
                .then_with(|| {
                    crate::worklog::stem(&left.path).cmp(&crate::worklog::stem(&right.path))
                })
        });
    }

    if quickfix {
        return if scope == Scope::Stale {
            Ok(render_quickfix_stale(
                root,
                &entry_notes,
                &dossier_notes,
                palette,
                today,
            ))
        } else {
            Ok(render_quickfix(
                root,
                &entry_notes,
                &dossier_notes,
                scope,
                palette,
                today,
            ))
        };
    }

    let mut sections: Vec<(Section, Vec<String>)> = Vec::new();

    for &section in scope.sections() {
        let mut lines = Vec::new();

        // Entries are listed while they still have something open, and never
        // in `FINISHED`: a task ticked off in a day's notes has served its
        // purpose, and the entry is its own record. `SourceKind::shows` is the
        // rule; `push_source` drops a source with nothing for this section.
        for note in &entry_notes {
            if note.kind.shows(section) {
                push_source(&mut lines, note.lines(section, scope, palette, today));
            }
        }
        for note in &dossier_notes {
            push_source(&mut lines, note.lines(section, scope, palette, today));
        }

        if !lines.is_empty() {
            sections.push((section, lines));
        }
    }

    Ok(assemble(&sections, palette, empty_message(scope)))
}

/// The line a stale run prints when every section would be empty.
const fn empty_message(scope: Scope) -> &'static str {
    match scope {
        Scope::Stale => NOTHING_STALE,
        Scope::Actions | Scope::All => NOTHING_ACTIONABLE,
    }
}

/// The one dossier a filtered run prints.
fn render_one(files: &mut Files, path: &Path, context: &RenderContext<'_>) -> Result<String> {
    let RenderContext {
        root,
        scope,
        quickfix,
        palette,
        today,
        dirty,
        blame,
    } = *context;
    let note = dossier_note(files, root, path, palette, dirty, blame)?;

    if quickfix {
        return if scope == Scope::Stale {
            Ok(render_quickfix_stale(
                root,
                &[],
                std::slice::from_ref(&note),
                palette,
                today,
            ))
        } else {
            Ok(render_quickfix(
                root,
                &[],
                std::slice::from_ref(&note),
                scope,
                palette,
                today,
            ))
        };
    }

    let mut sections: Vec<(Section, Vec<String>)> = Vec::new();

    for &section in scope.sections() {
        let lines = note.lines(section, scope, palette, today);
        if !lines.is_empty() {
            sections.push((section, lines));
        }
    }

    Ok(assemble(&sections, palette, empty_message(scope)))
}

/// Read one dossier and, when it is safe and useful, give it line ages.
///
/// A dossier with nothing open has no stale task to mark, a dirty one has no
/// stable history to ask about, and a blame failure only costs that note its
/// markers. None of those is a reason to fail the run.
fn dossier_note(
    files: &mut Files,
    root: &Path,
    path: &Path,
    palette: Palette,
    dirty: Option<&HashSet<String>>,
    blame: &Blame<'_>,
) -> Result<Note> {
    let note = Note::read(
        files,
        path,
        &crate::worklog::stem(path),
        SourceKind::Dossier,
        palette,
    )?;

    if !note.has_open() {
        return Ok(note);
    }

    let Some(dirty) = dirty else {
        return Ok(note);
    };

    let name = sources::relative_text(path, root);
    if dirty.contains(&name) {
        return Ok(note);
    }

    match blame(path) {
        Ok(dates) => Ok(note.with_lines(dates)),
        Err(error) => {
            eprintln!(
                "{}",
                style::for_stderr().warning_line(format_args!(
                    "could not read task ages for '{}': {error:#}",
                    crate::worklog::stem(path)
                ))
            );
            Ok(note)
        }
    }
}

/// One `path:line:column: text` line per task, in the listing's order.
///
/// The sections print in their usual order, and each section keeps its usual
/// source order; within a source the tasks are in document order. Only tasks
/// that belong to a section are locations: ancestors and heading lines are
/// context, not places to jump to. The path is relative to the repository root
/// and uses `/` on every platform, and the column is the byte column of the
/// bullet's `-`, which is what an editor's `%c` expects.
fn render_quickfix(
    root: &Path,
    entries: &[Note],
    dossiers: &[Note],
    scope: Scope,
    palette: Palette,
    today: NaiveDate,
) -> String {
    let mut lines = Vec::new();

    for &section in scope.sections() {
        for note in entries.iter().chain(dossiers) {
            let path = sources::relative_text(&note.path, root);
            for position in note.positions(section, scope, today) {
                let location = format!("{path}:{}:{}:", position.line, position.column);
                lines.push(format!(
                    "{} {}",
                    palette.path().paint(&location),
                    position.text
                ));
            }
        }
    }

    lines.join("\n")
}

/// The stale quickfix view: every stale location, oldest first.
///
/// The tree keeps its sections, because a reader needs to know whether a task
/// is to be done or chased. A quickfix list is a queue, so this one drops the
/// section order and sorts by age across entries and dossiers alike. The task
/// marker still says what kind of work the location is.
fn render_quickfix_stale(
    root: &Path,
    entries: &[Note],
    dossiers: &[Note],
    palette: Palette,
    today: NaiveDate,
) -> String {
    let mut locations: Vec<(String, Position)> = Vec::new();

    for note in entries.iter().chain(dossiers) {
        let path = sources::relative_text(&note.path, root);
        for &section in Scope::Stale.sections() {
            for position in note.positions(section, Scope::Stale, today) {
                locations.push((path.clone(), position));
            }
        }
    }

    locations.sort_by(|(left_path, left), (right_path, right)| {
        right
            .age
            .cmp(&left.age)
            .then_with(|| left_path.cmp(right_path))
            .then_with(|| left.line.cmp(&right.line))
    });

    locations
        .into_iter()
        .map(|(path, position)| {
            let location = format!("{path}:{}:{}:", position.line, position.column);
            format!("{} {}", palette.path().paint(&location), position.text)
        })
        .collect::<Vec<String>>()
        .join("\n")
}

/// The section headings and their trees, spaced so each dossier reads as its
/// own block.
///
/// A section rule is glued to whatever prints first under it: the blank line
/// that sets a dossier off from what came before it is added by the caller, and
/// the first thing in a section gets none. Sections are told apart by two blank
/// lines, so the wider gap is what says a new heading has started rather than a
/// new dossier.
fn assemble(sections: &[(Section, Vec<String>)], palette: Palette, empty: &str) -> String {
    if sections.is_empty() {
        return empty.to_owned();
    }

    let mut blocks: Vec<String> = Vec::new();
    for (section, lines) in sections {
        let rule = format!("{SECTION_RULE} {} {SECTION_RULE}", section.heading());
        let mut block = format!("{}\n", palette.section(*section).paint(&rule));
        for line in lines {
            block.push_str(line);
            block.push('\n');
        }
        blocks.push(block);
    }

    let mut listing = blocks.join("\n\n");

    // Every block ends with the newline of its last line, and `run` writes the
    // listing with `output::stdout` and supplies the one line ending the output
    // should have. Dropping the block's own keeps a blank line from appearing
    // after the last task -- and keeps this path and the empty one ending the
    // same way.
    if listing.ends_with('\n') {
        listing.pop();
    }

    listing
}

/// Where a note's line ages come from.
enum NoteDates {
    /// One date per line, as `git blame` found them.
    Lines(Vec<Option<NaiveDate>>),
    /// The note's own date, for every line; entries use this.
    Uniform(NaiveDate),
}

/// One note, read and parsed once so every section draws from the same outline.
struct Note {
    /// The heading as it prints, already painted.
    heading: String,
    /// Everything the file has to say about tasks, by heading.
    outline: Outline,
    /// Whether the note is an entry or a dossier.
    kind: SourceKind,
    /// Where the note is, for the quickfix view.
    path: PathBuf,
    /// What each line's age is based on, when the note has any.
    dates: Option<NoteDates>,
}

impl Note {
    /// Read `path` as a note titled `heading`.
    fn read(
        files: &mut Files,
        path: &Path,
        heading: &str,
        kind: SourceKind,
        palette: Palette,
    ) -> Result<Self> {
        let contents = files.read(path)?;

        Ok(Self {
            heading: palette.heading().paint(&format!("# {heading}")),
            outline: Outline::parse(contents),
            kind,
            path: path.to_path_buf(),
            dates: None,
        })
    }

    /// Give every line the note's own date.
    fn with_uniform(mut self, date: NaiveDate) -> Self {
        self.dates = Some(NoteDates::Uniform(date));
        self
    }

    /// Give the lines the dates `git blame` found for them.
    fn with_lines(mut self, dates: Vec<Option<NaiveDate>>) -> Self {
        self.dates = Some(NoteDates::Lines(dates));
        self
    }

    /// Whether any task in the note is still open.
    fn has_open(&self) -> bool {
        self.outline.has_open()
    }

    /// The stale view of this note's ages, when it has any.
    fn stale(&self, today: NaiveDate, only: bool) -> Option<Stale<'_>> {
        let ages = match &self.dates {
            Some(NoteDates::Lines(dates)) => Ages::Lines(dates),
            Some(NoteDates::Uniform(date)) => Ages::Uniform(*date),
            None => return None,
        };

        Some(Stale {
            ages,
            today,
            threshold: STALE_DAYS,
            only,
        })
    }

    /// The stale tasks in this note, and the oldest of them.
    fn staleness(&self, today: NaiveDate) -> StaleStats {
        let Some(stale) = self.stale(today, false) else {
            return StaleStats::default();
        };

        self.outline.stale_stats(stale)
    }

    /// The lines this note prints in `section`, empty when it prints none.
    fn lines(
        &self,
        section: Section,
        scope: Scope,
        palette: Palette,
        today: NaiveDate,
    ) -> Vec<String> {
        let only = scope == Scope::Stale;
        let stale = self.stale(today, only);

        // A note with no usable history has no stale task. Without this, the
        // stale view would fall back to its unfiltered sections and print the
        // whole note.
        if only && stale.is_none() {
            return Vec::new();
        }

        let lines = self
            .outline
            .render_with(self.kind, section, scope, palette, stale);
        if lines.is_empty() {
            return lines;
        }

        let mut shown = Vec::with_capacity(lines.len().saturating_add(1));
        shown.push(self.heading.clone());
        shown.extend(lines);
        shown
    }

    /// The tasks this note prints in `section`, as quickfix locations.
    fn positions(&self, section: Section, scope: Scope, today: NaiveDate) -> Vec<Position> {
        let only = scope == Scope::Stale;
        let stale = self.stale(today, only);

        if only && stale.is_none() {
            return Vec::new();
        }

        self.outline
            .positions_with(self.kind, section, scope, stale)
    }
}

/// Append one source's block to a section, set off from the block before it.
///
/// The first source in a section gets no blank line: the rule above it is what
/// separates it, and keeping it hard against the rule is what stops a heading
/// from floating away from the section it belongs to. Every source after that
/// -- entry or dossier alike -- gets exactly one blank line, so both kinds
/// begin the same way on screen.
fn push_source(lines: &mut Vec<String>, shown: Vec<String>) {
    if shown.is_empty() {
        return;
    }

    if !lines.is_empty() {
        lines.push(String::new());
    }

    lines.extend(shown);
}

/// A daily entry: its path, and how it is announced.
struct Entry {
    path: PathBuf,
    heading: String,
    date: NaiveDate,
}

/// Every daily entry, oldest date first.
///
/// The date comes from the file name rather than from the filesystem, because
/// a day is what the entry is about. A file in `entries/` that is not named
/// after a date is not an entry, and is skipped.
fn read_entries(files: &mut Files, root: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();

    for source in sources::read_markdown(files, root, ENTRIES_DIR)? {
        let Some(date) = sources::date_of(&source.path) else {
            continue;
        };

        entries.push(Entry {
            path: source.path,
            heading: format!("{date} (entry)"),
            date,
        });
    }

    // Oldest first: the work that has been waiting longest is the work to
    // pick up first, and an ISO date sorts as text.
    entries.sort_by(|left, right| left.heading.cmp(&right.heading));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use anyhow::Context;

    use super::*;
    use crate::cli::ListingArgs;
    use crate::commands::tests::Scratch;

    /// A dossier with unfinished, blocked and finished work in it.
    const DOSSIER: &str = "\
# 1234 - refactor auth
- [x] Check current auth docs
- [o] Split auth.rs
  - [x] Data structures
  - [?] API: waiting on John
- [x] Create tests
  - [o] Data structures
    - [ ] Evil path
";

    /// Arguments that list everything.
    fn args(all: bool) -> TasksArgs {
        TasksArgs {
            filter: None,
            menu: false,
            listing: ListingArgs { all, stale: false },
            quickfix: false,
        }
    }

    /// Arguments for the quickfix view, listing everything.
    fn quickfix_args(all: bool) -> TasksArgs {
        TasksArgs {
            quickfix: true,
            ..args(all)
        }
    }

    /// Arguments for the stale view.
    fn stale_args(quickfix: bool) -> TasksArgs {
        TasksArgs {
            quickfix,
            listing: ListingArgs {
                all: false,
                stale: true,
            },
            ..args(false)
        }
    }

    /// A scratch repository with an initial commit, so blame has a `HEAD`.
    fn committed(name: &str) -> Scratch {
        let scratch = Scratch::new(name).unwrap();
        scratch.init_git();
        scratch
    }

    /// Commit everything currently in `scratch`.
    fn commit(scratch: &Scratch) {
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-qm", "base"]);
    }

    /// `days` before the fixed test day.
    fn ago(days: u64) -> NaiveDate {
        fixed_today()
            .checked_sub_days(chrono::Days::new(days))
            .unwrap()
    }

    /// The day the command tests run on, so an entry's age is fixed.
    fn fixed_today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 21).unwrap()
    }

    /// No history, for tests that do not care about ages.
    fn no_blame(_: &Path) -> Vec<Option<NaiveDate>> {
        Vec::new()
    }

    /// The old four-argument entry point, with a fixed day and no ages.
    ///
    /// It keeps the existing tests reading as before; a test that needs stale
    /// ages calls `super::run_in` with its own blame function.
    fn run_in(
        root: &Path,
        args: &TasksArgs,
        palette: Palette,
        picker: impl Fn(&[PathBuf]) -> Result<PathBuf>,
    ) -> Result<String> {
        let blame = |path: &Path| Ok(no_blame(path));
        super::run_in(root, args, palette, fixed_today(), &blame, picker)
    }

    /// A picker that fails the test if it is ever consulted.
    fn no_picker(_: &[PathBuf]) -> Result<PathBuf> {
        anyhow::bail!("the picker should not have been opened")
    }

    /// One section of a run's output, headed and all.
    fn section(output: &str, heading: &str) -> String {
        let opened = format!("{SECTION_RULE} {heading} {SECTION_RULE}");
        let start = output
            .find(&opened)
            .unwrap_or_else(|| panic!("no {heading} section in:\n{output}"));
        let header_end = start.saturating_add(opened.len());

        // The next rule after this heading's own line ends the section.
        let end = output
            .get(header_end..)
            .and_then(|rest| rest.find(SECTION_RULE))
            .map_or(output.len(), |offset| header_end.saturating_add(offset));

        output
            .get(start..end)
            .unwrap_or_default()
            .trim_end()
            .to_owned()
    }

    /// Give a file a modification time, so recency is not a race.
    fn set_modified(path: &Path, when: SystemTime) {
        let file = fs::File::options()
            .write(true)
            .open(path)
            .unwrap_or_else(|error| panic!("could not open '{}': {error}", path.display()));
        file.set_modified(when).unwrap();
    }

    /// A scratch root holding [`DOSSIER`].
    fn with_dossier(name: &str) -> Scratch {
        let scratch = Scratch::new(name).unwrap();
        scratch
            .write("dossiers/1234 - refactor auth.md", DOSSIER)
            .unwrap();
        scratch
    }

    #[test]
    fn lists_pending_and_blocked_without_all() {
        let scratch = with_dossier("tasks-pending");
        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert!(out.contains("=== ACTIONABLE ==="), "{out}");
        assert!(out.contains("=== BLOCKED ==="), "{out}");
        assert!(!out.contains("=== FINISHED ==="), "{out}");
        assert!(out.contains("# 1234 - refactor auth\n"), "{out}");
        assert!(out.contains("- [o] Split auth.rs\n"), "{out}");
        assert!(
            out.contains("- [o] Split auth.rs\n  - [?] API: waiting on John"),
            "{out}"
        );
        assert!(
            out.contains("- [x] Create tests\n  - [o] Data structures\n"),
            "{out}"
        );
    }

    #[test]
    fn the_rule_sits_against_its_first_dossier_and_sections_by_two_blanks() {
        let scratch = with_dossier("tasks-spacing");
        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        // The whole listing, so the gap against the rule and the gap between
        // two sections are both pinned rather than sampled. No trailing
        // newline: `run` adds the one line ending the output should have, and a
        // second one would leave a blank line after the last task.
        assert_eq!(
            out,
            "\
=== ACTIONABLE ===
# 1234 - refactor auth
- [o] Split auth.rs
- [x] Create tests
  - [o] Data structures
    - [ ] Evil path


=== BLOCKED ===
# 1234 - refactor auth
- [o] Split auth.rs
  - [?] API: waiting on John"
        );
    }

    #[test]
    fn every_source_is_set_off_from_the_one_before_it() {
        let scratch = with_dossier("tasks-entry-spacing");
        scratch
            .write("entries/2026-09-21.md", "## Notes\n- [ ] Newer entry\n")
            .unwrap();
        scratch
            .write("entries/2026-09-20.md", "## Notes\n- [ ] Older entry\n")
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        // The rule is glued to the first entry, and every source after it --
        // the newer entry and the dossier alike -- is set off by one blank
        // line. Entries and dossiers begin the same way on screen.
        assert!(
            out.contains(
                "=== ACTIONABLE ===\n\
                 # 2026-09-20 (entry)\n- [ ] Older entry\n\n\
                 # 2026-09-21 (entry)\n- [ ] Newer entry\n\n\
                 # 1234 - refactor auth\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn dossier_headings_are_printed_without_the_template_ones() {
        let scratch = Scratch::new("tasks-dossier-headings").unwrap();
        scratch
            .write(
                "dossiers/1 - trip.md",
                "\
# 1 - trip
## Pending
### before the trip
- [ ] pack
### during the trip
- [ ] drive
- [?] wait
## Completed
### before the trip
- [x] book
",
            )
            .unwrap();

        let narrow = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        assert_eq!(
            section(&narrow, "ACTIONABLE"),
            "\
=== ACTIONABLE ===
# 1 - trip
### before the trip
- [ ] pack
### during the trip
- [ ] drive",
            "{narrow}"
        );
        assert_eq!(
            section(&narrow, "BLOCKED"),
            "\
=== BLOCKED ===
# 1 - trip
### during the trip
- [?] wait",
            "{narrow}"
        );
        assert!(!narrow.contains("## Pending"), "{narrow}");
        assert!(!narrow.contains("## Completed"), "{narrow}");

        let wide = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();
        assert_eq!(
            section(&wide, "FINISHED"),
            "\
=== FINISHED ===
# 1 - trip
### before the trip
- [x] book",
            "{wide}"
        );
        assert!(!wide.contains("## Completed"), "{wide}");
    }

    #[test]
    fn a_dossier_keeps_its_notes_heading() {
        let scratch = Scratch::new("tasks-dossier-notes").unwrap();
        scratch
            .write("dossiers/1 - notes.md", "## Notes\n- [ ] buy shampoo\n")
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert!(out.contains("## Notes\n- [ ] buy shampoo"), "{out}");
    }

    #[test]
    fn an_entry_hides_notes_only_while_it_is_the_only_section() {
        let scratch = Scratch::new("tasks-entry-headings").unwrap();
        scratch
            .write("entries/2026-09-20.md", "## Notes\n- [ ] buy shampoo\n")
            .unwrap();

        let alone = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        assert!(!alone.contains("## Notes"), "{alone}");
        assert!(alone.contains("- [ ] buy shampoo"), "{alone}");

        scratch
            .write(
                "entries/2026-09-20.md",
                "\
## Notes
- [ ] buy shampoo
## Meeting
- [ ] prep slides
",
            )
            .unwrap();

        let together = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        assert!(
            together.contains("## Notes\n- [ ] buy shampoo\n## Meeting\n- [ ] prep slides"),
            "{together}"
        );
    }

    #[test]
    fn tasks_under_a_wait_are_hidden_until_all() {
        let scratch = Scratch::new("tasks-waiting-subtree").unwrap();
        scratch
            .write(
                "dossiers/7 - blocked.md",
                "- [?] Waiting on John\n  - [ ] Do X\n  - [o] Do Y\n",
            )
            .unwrap();

        let narrow = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        assert_eq!(
            section(&narrow, "BLOCKED"),
            "=== BLOCKED ===\n# 7 - blocked\n- [?] Waiting on John  [held up: 2]",
            "{narrow}"
        );
        // The work under the wait is not actionable either, so a plain run
        // has nothing to say about it anywhere.
        assert!(!narrow.contains("Do X"), "{narrow}");
        assert!(!narrow.contains("Do Y"), "{narrow}");

        let wide = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();
        assert_eq!(
            section(&wide, "BLOCKED"),
            "=== BLOCKED ===\n# 7 - blocked\n- [?] Waiting on John\n  - [ ] Do X\n  - [o] Do Y",
            "{wide}"
        );
    }

    #[test]
    fn colour_paints_the_rules_the_headings_and_the_markers() {
        let scratch = with_dossier("tasks-colour");
        let out = run_in(scratch.path(), &args(false), Palette::ON, no_picker).unwrap();

        assert!(
            out.contains("\x1b[1;34m=== ACTIONABLE ===\x1b[0m"),
            "{out:?}"
        );
        assert!(
            out.contains("\x1b[1m# 1234 - refactor auth\x1b[0m"),
            "{out:?}"
        );
        // The marker carries the colour, and the text after it keeps the
        // terminal's own foreground.
        assert!(
            out.contains("- \x1b[36m[o]\x1b[0m Split auth.rs"),
            "{out:?}"
        );
        assert!(out.contains("- \x1b[34m[ ]\x1b[0m Evil path"), "{out:?}");
        // A finished task is only the way to the open work below it here, so
        // the whole line recedes rather than its marker taking a hue.
        assert!(out.contains("\x1b[2m- [x] Create tests\x1b[0m"), "{out:?}");
    }

    #[test]
    fn colour_off_leaves_no_escape_in_the_output() {
        let scratch = with_dossier("tasks-plain");
        let out = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();

        assert!(!out.contains('\x1b'), "{out:?}");
    }

    #[test]
    fn adds_the_finished_section_with_all() {
        let scratch = with_dossier("tasks-all");
        let out = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();
        let finished = section(&out, "FINISHED");

        assert_eq!(
            finished,
            "=== FINISHED ===\n# 1234 - refactor auth\n- [x] Check current auth docs\n- [o] Split auth.rs\n  - [x] Data structures",
            "{out}"
        );
    }

    #[test]
    fn prints_nothing_pending_when_there_is_nothing_to_show() {
        let scratch = Scratch::new("tasks-empty").unwrap();
        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert_eq!(out, NOTHING_ACTIONABLE);
    }

    #[test]
    fn a_missing_directory_is_not_an_error() {
        let scratch = Scratch::new("tasks-no-dirs").unwrap();
        assert!(run_in(scratch.path(), &args(true), Palette::OFF, no_picker).is_ok());
    }

    #[test]
    fn an_unreadable_note_is_skipped_not_fatal() {
        let scratch = with_dossier("tasks-unreadable");
        // A directory that ends in `.md` passes the extension check and then
        // fails to read; one like it must not hide the dossiers that are fine.
        fs::create_dir_all(scratch.path().join("dossiers/broken.md")).unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert!(out.contains("# 1234 - refactor auth"), "{out}");
        assert!(!out.contains("broken.md"), "{out}");
    }

    #[test]
    fn lists_a_sealed_dossier_nowhere() {
        let scratch = Scratch::new("tasks-sealed").unwrap();
        scratch
            .write(
                "dossiers/9999 - sealed.md",
                "---\nsealed: 2026-09-21\n---\n- [ ] Never to be seen\n",
            )
            .unwrap();
        scratch
            .write("dossiers/1234 - open.md", "- [ ] Visible\n")
            .unwrap();

        let out = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();

        assert!(out.contains("- [ ] Visible"), "{out}");
        assert!(!out.contains("Never to be seen"), "{out}");
    }

    #[test]
    fn prints_entries_before_dossiers_with_their_date() {
        let scratch = with_dossier("tasks-entries");
        scratch
            .write("entries/2026-09-19.md", "## Notes\n- [ ] From the entry\n")
            .unwrap();
        scratch
            .write("entries/2026-09-21.md", "## Notes\n- [ ] Later\n")
            .unwrap();
        scratch
            .write("entries/not-a-date.md", "## Notes\n- [ ] Skipped\n")
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        let later = out.find("# 2026-09-21 (entry)").unwrap();
        let earlier = out.find("# 2026-09-19 (entry)").unwrap();
        let dossier = out.find("# 1234 - refactor auth").unwrap();

        // Oldest first: the entry that has waited longest is the one to pick
        // up first, and the dossiers follow every entry.
        assert!(earlier < later, "{out}");
        assert!(later < dossier, "{out}");
        assert!(!out.contains("Skipped"), "{out}");
        assert!(!out.contains("## Notes"), "{out}");
    }

    #[test]
    fn dossiers_print_most_recently_modified_first() {
        let scratch = with_dossier("tasks-dossier-order");
        scratch
            .write("dossiers/5 - other.md", "- [ ] Elsewhere\n")
            .unwrap();
        let now = SystemTime::now();
        set_modified(
            &scratch.path().join("dossiers/1234 - refactor auth.md"),
            now,
        );
        set_modified(
            &scratch.path().join("dossiers/5 - other.md"),
            now - Duration::from_secs(600),
        );

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        let newest = out
            .find("# 1234 - refactor auth")
            .expect("the newest dossier is missing");
        let oldest = out
            .find("# 5 - other")
            .expect("the older dossier is missing");

        assert!(newest < oldest, "the newest dossier prints first:\n{out}");
    }

    #[test]
    fn dossiers_sharing_a_modification_time_print_by_name() {
        let scratch = with_dossier("tasks-dossier-tie");
        scratch
            .write("dossiers/5 - other.md", "- [ ] Elsewhere\n")
            .unwrap();
        let when = SystemTime::now() - Duration::from_secs(60);
        set_modified(
            &scratch.path().join("dossiers/1234 - refactor auth.md"),
            when,
        );
        set_modified(&scratch.path().join("dossiers/5 - other.md"), when);

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();
        let lower = out
            .find("# 1234 - refactor auth")
            .expect("the lower name is missing");
        let higher = out.find("# 5 - other").expect("the higher name is missing");

        // A fresh clone stamps every file with one time, so the name is what
        // decides the whole order there.
        assert!(lower < higher, "the lower name prints first:\n{out}");
    }

    #[test]
    fn the_menu_offers_dossiers_most_recently_modified_first() {
        let scratch = with_dossier("tasks-menu-order");
        scratch
            .write("dossiers/5 - other.md", "- [ ] Elsewhere\n")
            .unwrap();
        let now = SystemTime::now();
        set_modified(
            &scratch.path().join("dossiers/1234 - refactor auth.md"),
            now,
        );
        set_modified(
            &scratch.path().join("dossiers/5 - other.md"),
            now - Duration::from_secs(600),
        );

        // The picker is handed the same sorted list the listing prints, not
        // whatever order the filesystem happens to hand back.
        let picked = |candidates: &[PathBuf]| {
            assert_eq!(candidates.len(), 2, "both dossiers should be offered");
            let first = candidates.first().context("there was nothing to pick")?;
            assert_eq!(crate::worklog::stem(first), "1234 - refactor auth");

            Ok(first.clone())
        };
        let menu = TasksArgs {
            filter: None,
            menu: true,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: false,
        };
        let out = run_in(scratch.path(), &menu, Palette::OFF, picked).unwrap();

        assert!(out.contains("# 1234 - refactor auth"), "{out}");
    }

    #[test]
    fn a_finished_entry_task_is_printed_nowhere() {
        let scratch = with_dossier("tasks-entry-finished");
        scratch
            .write(
                "entries/2026-09-19.md",
                "## Notes\n- [x] Done that day\n- [ ] Still open\n",
            )
            .unwrap();

        let out = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();

        assert!(out.contains("- [ ] Still open"), "{out}");
        assert!(
            !out.contains("Done that day"),
            "a finished entry task is not listed, even with --all:\n{out}"
        );
        // The finished section is the dossier's, and the dossier here has
        // nothing closed in it.
        let finished = section(&out, "FINISHED");
        assert!(!finished.contains("2026-09-19"), "{out}");
    }

    #[test]
    fn a_dossier_with_only_finished_tasks_shows_up_with_all() {
        let scratch = Scratch::new("tasks-closed-only").unwrap();
        scratch
            .write("dossiers/1 - done.md", "- [x] All over\n")
            .unwrap();

        assert_eq!(
            run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap(),
            NOTHING_ACTIONABLE
        );

        let out = run_in(scratch.path(), &args(true), Palette::OFF, no_picker).unwrap();
        assert!(out.contains("# 1 - done\n- [x] All over"), "{out}");
    }

    #[test]
    fn a_filter_narrows_the_run_to_one_dossier() {
        let scratch = with_dossier("tasks-filter");
        scratch
            .write("dossiers/2 - other.md", "- [ ] Elsewhere\n")
            .unwrap();

        let filtered = TasksArgs {
            filter: Some(Filter::Matching("other".to_owned())),
            menu: false,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: false,
        };
        let out = run_in(scratch.path(), &filtered, Palette::OFF, no_picker).unwrap();

        // One dossier, one section: the rule sits against it, and the listing
        // carries no trailing newline of its own.
        assert_eq!(out, "=== ACTIONABLE ===\n# 2 - other\n- [ ] Elsewhere");
        assert!(!out.contains("refactor auth"), "{out}");
    }

    #[test]
    fn a_filter_that_matches_nothing_is_an_error() {
        let scratch = with_dossier("tasks-no-match");
        let filtered = TasksArgs {
            filter: Some(Filter::Matching("nonsense".to_owned())),
            menu: false,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: false,
        };

        let error = run_in(scratch.path(), &filtered, Palette::OFF, no_picker).unwrap_err();
        assert!(error.to_string().contains("no dossier matches"), "{error}");
    }

    #[test]
    fn a_bare_filter_asks_when_dossiers_share_the_newest_time() {
        let scratch = with_dossier("tasks-tied");
        scratch
            .write("dossiers/5 - other.md", "- [ ] Elsewhere\n")
            .unwrap();
        let when = SystemTime::now() - Duration::from_secs(60);
        set_modified(
            &scratch.path().join("dossiers/1234 - refactor auth.md"),
            when,
        );
        set_modified(&scratch.path().join("dossiers/5 - other.md"), when);

        // A fresh checkout stamps every file with one time, so the tie is the
        // normal case, and the picker is what tells them apart.
        let picked = |candidates: &[PathBuf]| {
            assert_eq!(candidates.len(), 2, "the picker should offer both");
            // Name order breaks the tie, so the lowest name is first.
            candidates
                .last()
                .cloned()
                .context("there was nothing to pick")
        };
        let filtered = TasksArgs {
            filter: Some(Filter::Newest),
            menu: false,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: false,
        };
        let out = run_in(scratch.path(), &filtered, Palette::OFF, picked).unwrap();

        assert!(out.contains("Elsewhere"), "{out}");
        assert!(!out.contains("refactor auth"), "{out}");
    }

    #[test]
    fn a_bare_filter_takes_the_one_newest_dossier() {
        let scratch = with_dossier("tasks-one-newest");
        scratch
            .write("dossiers/5 - other.md", "- [ ] Elsewhere\n")
            .unwrap();
        let now = SystemTime::now();
        set_modified(
            &scratch.path().join("dossiers/1234 - refactor auth.md"),
            now - Duration::from_secs(600),
        );
        set_modified(&scratch.path().join("dossiers/5 - other.md"), now);

        let filtered = TasksArgs {
            filter: Some(Filter::Newest),
            menu: false,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: false,
        };
        let out = run_in(scratch.path(), &filtered, Palette::OFF, no_picker).unwrap();

        assert!(
            out.contains("Elsewhere"),
            "expected the newest dossier:\n{out}"
        );
        assert!(!out.contains("refactor auth"), "{out}");
    }

    #[test]
    fn quickfix_prints_one_location_per_task_in_listing_order() {
        let scratch = with_dossier("tasks-quickfix");
        let out = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        // Section order first, source order within a section, and document
        // order within a source. `- [x] Create tests` is only the ancestor of
        // an open task here, so it is not a location of its own.
        assert_eq!(
            out,
            "\
dossiers/1234 - refactor auth.md:3:1: - [o] Split auth.rs
dossiers/1234 - refactor auth.md:7:3: - [o] Data structures
dossiers/1234 - refactor auth.md:8:5: - [ ] Evil path
dossiers/1234 - refactor auth.md:5:3: - [?] API: waiting on John"
        );
    }

    #[test]
    fn numbered_tasks_render_and_keep_their_numbers() {
        let scratch = Scratch::new("tasks-numbered").unwrap();
        scratch
            .write(
                "dossiers/1 - numbered.md",
                "# 1 - numbered\n## Pending\n- [ ] task\n  1. [ ] task1\n  2. [ ] task2\n  3. [ ] task3\n",
            )
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert_eq!(
            out,
            "\
=== ACTIONABLE ===
# 1 - numbered
- [ ] task
  1. [ ] task1
  2. [ ] task2
  3. [ ] task3"
        );

        let quickfix = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            quickfix,
            "\
dossiers/1 - numbered.md:3:1: - [ ] task
dossiers/1 - numbered.md:4:3: 1. [ ] task1
dossiers/1 - numbered.md:5:3: 2. [ ] task2
dossiers/1 - numbered.md:6:3: 3. [ ] task3"
        );
    }

    #[test]
    fn tight_list_markers_still_parent_tasks() {
        let scratch = Scratch::new("tasks-tight").unwrap();
        scratch
            .write(
                "dossiers/1 - tight.md",
                "# 1 - tight\n## Pending\n-message\n  - [ ] dashed\n1.message\n  - [ ] numbered\n",
            )
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        // Both tight markers are bullets, and each task nests under its own
        // parent. Before the fix, `1.message` was invisible and its child was
        // attached to `-message` instead.
        assert_eq!(
            out,
            "\
=== ACTIONABLE ===
# 1 - tight
- message
  - [ ] dashed
1. message
  - [ ] numbered"
        );
    }

    #[test]
    fn quickfix_leaves_out_ancestors_and_note_headings() {
        let scratch = Scratch::new("tasks-quickfix-context").unwrap();
        scratch
            .write(
                "dossiers/1 - context.md",
                "# 1 - context\n## Notes\n- Some context\n  - [ ] A task\n",
            )
            .unwrap();

        let out = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        assert_eq!(out, "dossiers/1 - context.md:4:3: - [ ] A task");
    }

    #[test]
    fn quickfix_with_all_prints_finished_dossier_tasks_last() {
        let scratch = with_dossier("tasks-quickfix-all");
        let out = run_in(
            scratch.path(),
            &quickfix_args(true),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        let finished = "\
dossiers/1234 - refactor auth.md:2:1: - [x] Check current auth docs
dossiers/1234 - refactor auth.md:4:3: - [x] Data structures";
        assert!(out.ends_with(finished), "{out}");
        // A finished task with open work below it belongs to neither section.
        assert!(!out.contains("Create tests"), "{out}");
    }

    #[test]
    fn quickfix_with_all_lists_the_branch_a_wait_holds_up() {
        let scratch = Scratch::new("tasks-quickfix-blocked-all").unwrap();
        scratch
            .write(
                "dossiers/1 - wait.md",
                "- [?] Waiting on John\n  - [ ] Held up\n",
            )
            .unwrap();

        let narrow = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();
        assert_eq!(
            narrow,
            "dossiers/1 - wait.md:1:1: - [?] Waiting on John  [held up: 1]"
        );

        let wide = run_in(
            scratch.path(),
            &quickfix_args(true),
            Palette::OFF,
            no_picker,
        )
        .unwrap();
        assert_eq!(
            wide,
            "\
dossiers/1 - wait.md:1:1: - [?] Waiting on John
dossiers/1 - wait.md:2:3: - [ ] Held up"
        );
    }

    #[test]
    fn quickfix_lists_entries_before_dossiers_and_hides_finished_entry_tasks() {
        let scratch = with_dossier("tasks-quickfix-entry");
        scratch
            .write(
                "entries/2026-09-19.md",
                "## Notes\n- [x] Done that day\n- [ ] Still open\n",
            )
            .unwrap();

        let out = run_in(
            scratch.path(),
            &quickfix_args(true),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        let entry = "entries/2026-09-19.md:3:1: - [ ] Still open";
        assert!(out.contains(entry), "{out}");
        assert!(!out.contains("Done that day"), "{out}");

        let entry_at = out.find(entry).unwrap();
        let dossier_at = out.find("dossiers/1234 - refactor auth.md").unwrap();
        assert!(
            entry_at < dossier_at,
            "entries print before dossiers:\n{out}"
        );
    }

    #[test]
    fn quickfix_prints_nothing_when_there_is_nothing_to_list() {
        let scratch = Scratch::new("tasks-quickfix-empty").unwrap();
        let out = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        assert_eq!(out, "");
    }

    #[test]
    fn quickfix_narrows_to_the_filtered_dossier() {
        let scratch = with_dossier("tasks-quickfix-filter");
        scratch
            .write("dossiers/2 - other.md", "- [ ] Elsewhere\n")
            .unwrap();

        let filtered = TasksArgs {
            filter: Some(Filter::Matching("other".to_owned())),
            menu: false,
            listing: ListingArgs {
                all: false,
                stale: false,
            },
            quickfix: true,
        };
        let out = run_in(scratch.path(), &filtered, Palette::OFF, no_picker).unwrap();

        assert_eq!(out, "dossiers/2 - other.md:1:1: - [ ] Elsewhere");
    }

    #[test]
    fn quickfix_paints_the_location_only() {
        let scratch = with_dossier("tasks-quickfix-colour");
        let out = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::ON,
            no_picker,
        )
        .unwrap();

        assert!(
            out.contains(
                "\x1b[36mdossiers/1234 - refactor auth.md:3:1:\x1b[0m - [o] Split auth.rs"
            ),
            "{out:?}"
        );
        // The task text is not painted, just like doctor's message.
        assert!(!out.contains("\x1b[34m[o]\x1b[0m"), "{out:?}");
    }

    #[test]
    fn a_stale_dossier_task_carries_its_age_in_the_tree() {
        let scratch = committed("tasks-stale-tree");
        let content = "- [ ] old\n- [ ] fresh\n";
        scratch.write("dossiers/old.md", content).unwrap();
        commit(&scratch);
        let blame = |_: &Path| Ok(vec![Some(ago(70)), Some(ago(1))]);

        let out = super::run_in(
            scratch.path(),
            &args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            out,
            "=== ACTIONABLE ===\n# old\n- [ ] old  [stale: 70d]\n- [ ] fresh"
        );
    }

    #[test]
    fn the_stale_view_widens_blocked_and_prints_the_stale_children() {
        let scratch = committed("tasks-stale-blocked");
        let content = "- [?] wait\n  - [ ] child\n";
        scratch.write("dossiers/wait.md", content).unwrap();
        commit(&scratch);
        let blame = |_: &Path| Ok(vec![Some(ago(1)), Some(ago(70))]);

        let out = super::run_in(
            scratch.path(),
            &stale_args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            out,
            "=== BLOCKED ===\n# wait\n- [?] wait\n  - [ ] child  [stale: 70d]"
        );
    }

    #[test]
    fn the_default_quickfix_carries_the_stale_marker() {
        let scratch = committed("tasks-stale-quickfix");
        scratch.write("dossiers/old.md", "- [ ] old\n").unwrap();
        commit(&scratch);
        let blame = |_: &Path| Ok(vec![Some(ago(70))]);

        let out = super::run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(out, "dossiers/old.md:1:1: - [ ] old  [stale: 70d]");
    }

    #[test]
    fn the_stale_quickfix_orders_every_location_oldest_first() {
        let scratch = committed("tasks-stale-quickfix-order");
        scratch.write("dossiers/a.md", "- [ ] a\n").unwrap();
        scratch.write("dossiers/b.md", "- [ ] b\n").unwrap();
        commit(&scratch);
        let blame = |path: &Path| {
            let age = if path.ends_with("b.md") { 90 } else { 40 };
            Ok(vec![Some(ago(age))])
        };

        let out = super::run_in(
            scratch.path(),
            &stale_args(true),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            out,
            "dossiers/b.md:1:1: - [ ] b  [stale: 90d]\n\
             dossiers/a.md:1:1: - [ ] a  [stale: 40d]"
        );
    }

    #[test]
    fn an_entry_task_uses_the_entry_date() {
        let scratch = Scratch::new("tasks-stale-entry").unwrap();
        scratch
            .write("entries/2026-09-19.md", "- [ ] old entry task\n")
            .unwrap();

        let today = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let blame = |path: &Path| Ok(no_blame(path));
        let out = super::run_in(
            scratch.path(),
            &args(false),
            Palette::OFF,
            today,
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            out,
            "=== ACTIONABLE ===\n# 2026-09-19 (entry)\n\
             - [ ] old entry task  [stale: 72d]"
        );
    }

    #[test]
    fn a_dirty_dossier_is_not_blamed() {
        let scratch = committed("tasks-stale-dirty");
        scratch.write("dossiers/dirty.md", "- [ ] old\n").unwrap();
        commit(&scratch);
        scratch
            .write("dossiers/dirty.md", "- [ ] old\n- [ ] edited\n")
            .unwrap();
        let blame = |_: &Path| -> Result<Vec<Option<NaiveDate>>> {
            panic!("a dirty dossier should not be blamed")
        };

        let out = super::run_in(
            scratch.path(),
            &args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert!(out.contains("- [ ] old"), "{out}");
        assert!(!out.contains("[stale:"), "{out}");

        let stale = super::run_in(
            scratch.path(),
            &stale_args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();
        assert_eq!(stale, NOTHING_STALE);
    }

    #[test]
    fn a_finished_only_dossier_is_not_blamed() {
        let scratch = committed("tasks-stale-finished");
        scratch.write("dossiers/done.md", "- [x] done\n").unwrap();
        commit(&scratch);
        let blame = |_: &Path| -> Result<Vec<Option<NaiveDate>>> {
            panic!("a finished-only dossier should not be blamed")
        };

        let out = super::run_in(
            scratch.path(),
            &args(true),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert!(out.contains("- [x] done"), "{out}");
        assert!(!out.contains("[stale:"), "{out}");
    }

    #[test]
    fn the_stale_tree_puts_entries_first_then_the_oldest_dossier() {
        let scratch = committed("tasks-stale-order");
        scratch
            .write("entries/2026-07-01.md", "- [ ] entry\n")
            .unwrap();
        scratch.write("dossiers/a.md", "- [ ] a\n").unwrap();
        scratch.write("dossiers/b.md", "- [ ] b\n").unwrap();
        commit(&scratch);
        let today = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let old_a = today
            .checked_sub_days(chrono::Days::new(40))
            .unwrap_or(today);
        let old_b = today
            .checked_sub_days(chrono::Days::new(90))
            .unwrap_or(today);
        let blame = |path: &Path| {
            let date = if path.ends_with("b.md") { old_b } else { old_a };
            Ok(vec![Some(date)])
        };

        let out = super::run_in(
            scratch.path(),
            &stale_args(false),
            Palette::OFF,
            today,
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(
            out,
            "=== ACTIONABLE ===\n\
             # 2026-07-01 (entry)\n\
             - [ ] entry  [stale: 152d]\n\
             \n\
             # b\n\
             - [ ] b  [stale: 90d]\n\
             \n\
             # a\n\
             - [ ] a  [stale: 40d]"
        );
    }

    #[test]
    fn real_blame_marks_the_old_line_and_leaves_the_new_one_alone() {
        let scratch = Scratch::new("tasks-stale-real-blame").unwrap();
        scratch.init_git();
        let old = fixed_today()
            .checked_sub_days(chrono::Days::new(70))
            .unwrap_or_else(fixed_today);
        let recent = fixed_today()
            .checked_sub_days(chrono::Days::new(2))
            .unwrap_or_else(fixed_today);
        let old_commit = format!("{old}T12:00:00");
        let recent_commit = format!("{recent}T12:00:00");

        scratch.write("dossiers/real.md", "- [ ] old\n").unwrap();
        scratch.git(&["add", "dossiers/real.md"]);
        scratch.git_at(&["commit", "-qm", "old"], &old_commit);
        scratch
            .write("dossiers/real.md", "- [ ] old\n- [ ] new\n")
            .unwrap();
        scratch.git_at(&["commit", "-qam", "new"], &recent_commit);

        let blame = |path: &Path| git::blame_dates(scratch.path(), path);
        let out = super::run_in(
            scratch.path(),
            &args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert!(out.contains("- [ ] old  [stale: 70d]"), "{out}");
        assert!(out.contains("- [ ] new"), "{out}");
        assert!(!out.contains("- [ ] new  [stale:"), "{out}");
    }

    #[test]
    fn the_stale_view_has_its_own_empty_message() {
        let scratch = committed("tasks-stale-empty");
        scratch.write("dossiers/fresh.md", "- [ ] fresh\n").unwrap();
        commit(&scratch);
        let blame = |_: &Path| Ok(vec![Some(ago(1))]);

        let out = super::run_in(
            scratch.path(),
            &stale_args(false),
            Palette::OFF,
            fixed_today(),
            &blame,
            no_picker,
        )
        .unwrap();

        assert_eq!(out, NOTHING_STALE);
    }

    #[test]
    fn the_default_tree_announces_the_work_a_wait_hides() {
        let scratch = Scratch::new("tasks-held-up-tree").unwrap();
        scratch
            .write("dossiers/wait.md", "- [?] wait\n  - [ ] child\n")
            .unwrap();

        let out = run_in(scratch.path(), &args(false), Palette::OFF, no_picker).unwrap();

        assert_eq!(out, "=== BLOCKED ===\n# wait\n- [?] wait  [held up: 1]");
    }

    #[test]
    fn the_default_quickfix_announces_the_work_a_wait_hides() {
        let scratch = Scratch::new("tasks-held-up-quickfix").unwrap();
        scratch
            .write("dossiers/wait.md", "- [?] wait\n  - [ ] child\n")
            .unwrap();

        let out = run_in(
            scratch.path(),
            &quickfix_args(false),
            Palette::OFF,
            no_picker,
        )
        .unwrap();

        assert_eq!(out, "dossiers/wait.md:1:1: - [?] wait  [held up: 1]");
    }
}
