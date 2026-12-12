//! The text handling behind `bureau report`.
//!
//! Everything here is a pure function over strings: `commands::report` reads
//! the files and asks git for the diffs, and hands the text in. The fiddly
//! parts -- which days a dossier has, how a day's dossiers are ordered, how the
//! whole thing reads -- are therefore tested without a filesystem or a git.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;

use crate::fence::Fence;
use crate::heading;
use crate::style::Palette;
use crate::tasks::Tree;
use crate::worklog;

/// One dossier's worklog, as read from its file.
#[derive(Debug)]
pub struct Dossier {
    /// The dossier's name: its file name without the extension.
    pub name: String,
    /// Each linked `### date` block, in the order it appears in the file.
    pub days: Vec<(NaiveDate, String)>,
}

/// Everything the report is built from, with the reading already done.
#[derive(Debug)]
pub struct Input {
    /// First day of the period, inclusive.
    pub from: NaiveDate,
    /// Last day of the period, inclusive.
    pub to: NaiveDate,
    /// Every dossier in the repository, sealed ones included.
    pub dossiers: Vec<Dossier>,
    /// Entry contents by date, for the entries inside the period.
    pub entries: BTreeMap<NaiveDate, String>,
}

/// One day of the report, ready to print.
///
/// A day with no entry work and no dossier work is quiet. Quiet days are kept
/// in the list so [`render`] can see how far a gap reaches; it collapses runs
/// of them into one block.
#[derive(Debug)]
pub struct Day {
    /// The day.
    pub date: NaiveDate,
    /// The day's own notes, already rendered.
    pub entry: Vec<String>,
    /// Each dossier worked on that day, in the order it should print, with its
    /// worklog lines already rendered.
    pub dossiers: Vec<(String, Vec<String>)>,
}

/// What the diff half has to say about one dossier.
#[derive(Debug)]
pub enum Changes {
    /// The diff text, exactly as git emitted it.
    Diff(String),
    /// Git was asked and the period holds no changes for this dossier.
    None,
    /// Git could not be read, so there may be changes and this report cannot
    /// say. Never rendered as "no changes".
    Unavailable,
}

/// Build the report's days, oldest first.
///
/// Every day with an entry file or a dossier worklog line is present. When
/// `fill_to` is given, every calendar day up to that date -- and never past
/// [`Input::to`] -- is present too, so the report accounts for the whole
/// period rather than only its busy days. A day with nothing to print is quiet;
/// [`render`] collapses consecutive quiet days into one gap.
///
/// `None` is the present-only view: only days with something to print are
/// returned. The command fills for both filtered and unfiltered reports; a
/// filtered report's gaps are worded for its dossier in [`render`]. `fill_to`
/// is clamped to [`Input::to`] so a caller cannot make the list extend past the
/// report's own title.
///
/// Duplicate linked day headings in one dossier are merged in document order,
/// and a dossier whose worklog holds nothing to print is left out rather than
/// given an empty block.
#[must_use]
pub fn days(input: &Input, fill_to: Option<NaiveDate>) -> Vec<Day> {
    let mut blocks: BTreeMap<NaiveDate, BTreeMap<usize, String>> = BTreeMap::new();
    for (index, dossier) in input.dossiers.iter().enumerate() {
        for (date, block) in &dossier.days {
            if *date < input.from || *date > input.to {
                continue;
            }
            blocks
                .entry(*date)
                .or_default()
                .entry(index)
                .or_default()
                .push_str(block);
        }
    }

    let mut dates: BTreeSet<NaiveDate> = blocks.keys().copied().collect();
    dates.extend(
        input
            .entries
            .keys()
            .filter(|date| **date >= input.from && **date <= input.to)
            .copied(),
    );

    if let Some(fill_to) = fill_to {
        let end = fill_to.min(input.to);
        let mut date = input.from;
        while date <= end {
            dates.insert(date);
            let Some(next) = date.succ_opt() else {
                break;
            };
            date = next;
        }
    }

    let mut days = Vec::new();
    for date in dates {
        let entry_source = input.entries.get(&date);
        let entry = entry_source.map_or_else(Vec::new, |content| entry_lines(content));
        let linked =
            entry_source.map_or_else(Vec::new, |content| worklog::linked_dossiers(content));

        let present: Vec<usize> = blocks
            .get(&date)
            .map(|on_day| on_day.keys().copied().collect())
            .unwrap_or_default();

        let dossiers: Vec<(String, Vec<String>)> = order_day(&present, &linked, &input.dossiers)
            .into_iter()
            .filter_map(|index| {
                let dossier = input.dossiers.get(index)?;
                let block = blocks.get(&date)?.get(&index)?;
                let lines = Tree::parse(block).render_all();
                if lines.is_empty() {
                    return None;
                }
                Some((dossier.name.clone(), lines))
            })
            .collect();

        days.push(Day {
            date,
            entry,
            dossiers,
        });
    }

    // A present-only view has no gaps to show; drop the quiet days rather than
    // returning blocks that `render` would have to skip.
    if fill_to.is_none() {
        days.retain(|day| !is_quiet(day));
    }

    days
}

/// The dossiers in the order the report introduces them across the period.
///
/// The `# Git diff` blocks follow this order, so a dossier appears in the same
/// place in both halves of the report.
#[must_use]
pub fn dossier_order(days: &[Day]) -> Vec<String> {
    let mut order = Vec::new();

    for day in days {
        for (name, _) in &day.dossiers {
            if !order.contains(name) {
                order.push(name.clone());
            }
        }
    }

    order
}

/// The whole report: a title, the daily work, and the diffs.
///
/// Every dossier in scope gets a block in the diff section, so a dossier with
/// nothing to show is named and explained rather than silently missing. An
/// empty `diffs` slice means no diff section at all, which is what `--no-diff`
/// asks for and what a report with no dossier work produces anyway.
///
/// One heading level per thing: the title names the period, a day, a gap and the
/// diff section are `##`, and a dossier is `###` under either of them. A day
/// carries its weekday, a filtered report names the dossier under the title, and
/// a diff is fenced so it renders as code and wrapped in Neovim fold markers so
/// a reader can collapse it; the fence is as long as [`fence_width`] says.
///
/// A run of consecutive quiet days -- no entry work and no dossier work -- is
/// one `##` block. A single quiet day keeps the day heading; a longer run names
/// both ends and the inclusive number of days, so a period with a hole reads as
/// a calendar rather than as if the hole were never part of it. A quiet day
/// says `(No work logged)`; a run says `(No work logged over N days)`.
///
/// A filtered report's gaps are scoped to the dossier it read:
/// `(No work logged for this dossier)` and, for a run,
/// `(No work logged for this dossier over N days)`. It did not look at the day's
/// entry or at the other dossiers, so it cannot make the unfiltered claim.
///
/// Blank lines group the document: two before a `##`, one before a `###`,
/// whatever stands above -- the title alone, or the title and a scope line.
///
/// Colour marks that structure and nothing else. The title, the two heading
/// levels and the scaffolding around a diff take a hue; a bullet, a note and a
/// diff body are printed exactly as they were written, because a report's task
/// state is not what a reader is looking for.
#[must_use]
pub fn render(
    from: NaiveDate,
    to: NaiveDate,
    days: &[Day],
    diffs: &[(String, Changes)],
    scope: Option<&str>,
    palette: Palette,
) -> String {
    let mut lines = vec![palette.title().paint(&title(from, to))];

    if let Some(scope) = scope {
        lines.push(String::new());
        lines.push(format!("Dossier: {scope}"));
    }

    let filtered = scope.is_some();
    let mut index = 0;
    while let Some(day) = days.get(index) {
        lines.push(String::new());
        lines.push(String::new());

        if is_quiet(day) {
            let mut last = index;
            let mut end = day;
            while let Some(next) = days.get(last.saturating_add(1)) {
                if !is_quiet(next) {
                    break;
                }
                last = last.saturating_add(1);
                end = next;
            }

            if index == last {
                lines.push(palette.subheading().paint(&day_heading(day.date)));
                lines.push(quiet_line(filtered, None));
            } else {
                let count = last.saturating_sub(index).saturating_add(1);
                lines.push(
                    palette
                        .subheading()
                        .paint(&range_heading(day.date, end.date)),
                );
                lines.push(quiet_line(filtered, Some(count)));
            }

            index = last.saturating_add(1);
            continue;
        }

        lines.push(palette.subheading().paint(&day_heading(day.date)));

        if !day.entry.is_empty() {
            lines.extend(day.entry.iter().cloned());
        }

        for (name, body) in &day.dossiers {
            lines.push(String::new());
            lines.push(palette.dossier().paint(&format!("### {name}")));
            lines.extend(body.iter().cloned());
        }

        index = index.saturating_add(1);
    }

    if !diffs.is_empty() {
        lines.push(String::new());
        lines.push(String::new());
        lines.push(palette.subheading().paint("## Git diff"));

        for (index, (name, changes)) in diffs.iter().enumerate() {
            if index > 0 {
                lines.push(String::new());
            }
            lines.push(String::new());
            lines.push(palette.dossier().paint(&format!("### {name}")));

            match changes {
                Changes::Diff(body) => {
                    lines.push(palette.scaffold().paint("{{{ git diff"));

                    let fence = "`".repeat(fence_width(body));
                    lines.push(palette.scaffold().paint(&format!("{fence}diff")));
                    lines.extend(body.lines().map(str::to_owned));
                    lines.push(palette.scaffold().paint(&fence));
                    lines.push(palette.scaffold().paint("}}}"));
                }
                Changes::None => lines.push(String::from("(No git changes were found)")),
                Changes::Unavailable => {
                    lines.push(String::from("(Git changes could not be read)"));
                }
            }
        }
    }

    let mut output = lines.join("\n");
    output.push('\n');
    output
}

/// Whether a day printed nothing: no entry work and no dossier work.
const fn is_quiet(day: &Day) -> bool {
    day.entry.is_empty() && day.dossiers.is_empty()
}

/// The line under a gap: an unfiltered report can claim the period had no work,
/// while a filtered one can only speak for the dossier it read.
fn quiet_line(filtered: bool, count: Option<usize>) -> String {
    match (filtered, count) {
        (false, None) => String::from("(No work logged)"),
        (false, Some(count)) => format!("(No work logged over {count} days)"),
        (true, None) => String::from("(No work logged for this dossier)"),
        (true, Some(count)) => {
            format!("(No work logged for this dossier over {count} days)")
        }
    }
}

/// A day's `##` heading: the date and its weekday.
fn day_heading(date: NaiveDate) -> String {
    format!("## {date} ({})", date.format("%A"))
}

/// A run of quiet days as one `##` heading, inclusive at both ends.
fn range_heading(from: NaiveDate, to: NaiveDate) -> String {
    format!(
        "## {from} ({}) to {to} ({})",
        from.format("%A"),
        to.format("%A")
    )
}

/// The report's title: a day is named as a day, a period as a range.
fn title(from: NaiveDate, to: NaiveDate) -> String {
    if from == to {
        format!("# Report for {from}")
    } else {
        format!("# Report from {from} to {to}")
    }
}

/// A dossier's name as the dossier writes it in its own file.
///
/// A file name cannot hold everything a dossier name can -- `::` becomes `_` on
/// the way to disk -- so a report says the name the dossier gives itself. A
/// file with no `# ` title falls back to `fallback`, the file's stem.
#[must_use]
pub fn dossier_title(content: &str, fallback: &str) -> String {
    content
        .lines()
        .find_map(|line| match heading::parse(line) {
            Some((1, text)) => Some(text),
            _ => None,
        })
        .filter(|title| !title.is_empty())
        .map_or_else(|| fallback.to_owned(), str::to_owned)
}

/// The lines one entry contributes to its day.
///
/// The entry's own sections become the day's sections, one `#` deeper: its
/// `## Notes` prints as `### Notes`, and every level below goes one deeper
/// again. A heading prints when work sits under it, directly or in a
/// subsection of its own, so a section left empty does not print as an empty
/// heading; the entry's `# <date>` title is dropped because the day heading
/// already says it, and `## Worked on Dossiers` is dropped because the
/// dossiers print as blocks of their own. Prose is still out of scope: only
/// headings and bullets survive.
fn entry_lines(content: &str) -> Vec<String> {
    let text = worklog::without_links(content);
    let mut lines = Vec::new();
    let mut pending: Vec<(usize, String)> = Vec::new();
    let mut level = 0;
    let mut heading: Option<String> = None;
    let mut body = String::new();

    for line in text.split_inclusive('\n') {
        if let Some(found) = heading::level(line) {
            flush(&mut lines, &mut pending, level, heading.take(), &body);
            body.clear();

            level = if found > 1 { found } else { 0 };
            heading = (found > 1).then(|| demote(line));
        } else {
            body.push_str(line);
        }
    }

    flush(&mut lines, &mut pending, level, heading, &body);
    lines
}

/// Close one entry section, printing the headings that found work under them.
///
/// `pending` holds the headings opened but not yet printed. A heading at or
/// above one of them closes it: whatever that section was going to hold, it
/// will not hold this. Bullets print the whole pending chain with them, so a
/// `###` section keeps the `##` it belongs to -- unless that `##` never had
/// work under it, in which case nothing prints it at all.
fn flush(
    lines: &mut Vec<String>,
    pending: &mut Vec<(usize, String)>,
    level: usize,
    heading: Option<String>,
    body: &str,
) {
    while pending.last().is_some_and(|(opened, _)| *opened >= level) {
        pending.pop();
    }

    if let Some(heading) = heading {
        pending.push((level, heading));
    }

    let bullets = Tree::parse(body).render_all();
    if bullets.is_empty() {
        return;
    }

    lines.extend(pending.drain(..).map(|(_, heading)| heading));
    lines.extend(bullets);
}

/// A heading line, one level deeper.
fn demote(line: &str) -> String {
    format!("#{}", line.trim_end_matches(['\r', '\n']))
}

/// How many backticks a fence around `body` needs.
///
/// A fenced block is closed by the first line that has at most three spaces of
/// indentation, then a run of backticks at least as long as the opening fence,
/// and nothing else. A git diff can hold such a line: an unchanged code fence
/// in a dossier arrives as a context line, and a context line keeps the space
/// git marks it with. So the fence is made one backtick longer than anything
/// the body could close it with, and never shorter than `CommonMark`'s three.
fn fence_width(body: &str) -> usize {
    let longest = body
        .lines()
        .filter_map(|line| match Fence::run(line) {
            Some(('`', length)) => Some(length),
            _ => None,
        })
        .max()
        .unwrap_or(0);

    longest.saturating_add(1).max(3)
}

/// Whether any day has anything to print.
///
/// A report's list now includes quiet days so gaps can be shown, so this is
/// what tells such a day apart from a period with work in it. A period with no
/// work at all is refused before [`render`] ever sees it.
#[must_use]
pub fn has_work(days: &[Day]) -> bool {
    days.iter().any(|day| !is_quiet(day))
}

/// Why a report with no work at all is an error, worded for how it was asked.
///
/// An unfiltered report reads the entries, so it can tell "you never wrote an
/// entry" from "the entry you wrote holds no work". A filtered report never
/// reads them -- it is about one dossier -- so it says only that there is no
/// work, and never mentions entries it did not look at. A one-day period is
/// named as a day however it was asked for, `--from`/`--to` included.
#[must_use]
pub fn nothing_to_report(
    from: NaiveDate,
    to: NaiveDate,
    filtered: bool,
    any_entry: bool,
) -> String {
    if filtered {
        return if from == to {
            format!("no work in {from}")
        } else {
            format!("no work in the period {from} to {to}")
        };
    }

    match (from == to, any_entry) {
        (true, true) => format!("Entry found for {from} but no work found"),
        (true, false) => format!("No entry found for {from}"),
        (false, true) => format!("All entries from {from} to {to} contain no work"),
        (false, false) => format!("No entries found from {from} to {to}"),
    }
}

/// One day's dossier indices, in the order they print.
///
/// A dossier the day's entry links keeps the order the entry links it in; one
/// that has work but no link follows, by name. The entry is the day's own
/// record of what was touched, so it is what decides the order.
fn order_day(present: &[usize], linked: &[String], dossiers: &[Dossier]) -> Vec<usize> {
    let mut ordered: Vec<usize> = Vec::new();

    for name in linked {
        let found = present
            .iter()
            .copied()
            .find(|index| name_of(dossiers, *index) == name);

        if let Some(index) = found
            && !ordered.contains(&index)
        {
            ordered.push(index);
        }
    }

    let mut rest: Vec<usize> = present
        .iter()
        .copied()
        .filter(|index| !ordered.contains(index))
        .collect();
    rest.sort_by(|left, right| name_of(dossiers, *left).cmp(name_of(dossiers, *right)));
    ordered.extend(rest);

    ordered
}

/// A dossier's name, or the empty string when the index is not one.
fn name_of(dossiers: &[Dossier], index: usize) -> &str {
    dossiers
        .get(index)
        .map_or("", |dossier| dossier.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn input(dossiers: Vec<Dossier>, entries: &[(NaiveDate, &str)]) -> Input {
        input_between(date(2026, 9, 1), date(2026, 9, 30), dossiers, entries)
    }

    fn input_between(
        from: NaiveDate,
        to: NaiveDate,
        dossiers: Vec<Dossier>,
        entries: &[(NaiveDate, &str)],
    ) -> Input {
        Input {
            from,
            to,
            dossiers,
            entries: entries
                .iter()
                .map(|(date, content)| (*date, (*content).to_owned()))
                .collect(),
        }
    }

    fn dossier(name: &str, days: &[(NaiveDate, &str)]) -> Dossier {
        Dossier {
            name: name.to_owned(),
            days: days
                .iter()
                .map(|(date, block)| (*date, (*block).to_owned()))
                .collect(),
        }
    }

    /// The days an unfiltered report prints: the whole period is filled.
    fn filled(input: &Input) -> Vec<Day> {
        days(input, Some(input.to))
    }

    /// The days a present-only view prints: only what was actually logged.
    fn present(input: &Input) -> Vec<Day> {
        days(input, None)
    }

    #[test]
    fn a_day_keeps_the_order_its_entry_links() {
        let first = date(2026, 9, 20);
        let entry = "\
# 2026-09-20

## Notes
- [ ] buy shampoo

## Worked on Dossiers
- [B](<../dossiers/B.md>)
- [A](<../dossiers/A.md>)
";
        let built = input(
            vec![
                dossier("A", &[(first, "- did A\n")]),
                dossier("B", &[(first, "- did B\n")]),
                dossier("C", &[(first, "- did C\n")]),
            ],
            &[(first, entry)],
        );

        let days = present(&built);

        assert_eq!(days.len(), 1);
        let names: Vec<&str> = days
            .first()
            .unwrap()
            .dossiers
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        // The two the entry links come first, in the entry's order; the one it
        // does not link follows, on its own.
        assert_eq!(names, vec!["B", "A", "C"]);
    }

    #[test]
    fn an_unlinked_dossier_falls_back_to_name_order() {
        let first = date(2026, 9, 20);
        let built = input(
            vec![
                dossier("zeta", &[(first, "- z\n")]),
                dossier("alpha", &[(first, "- a\n")]),
            ],
            &[],
        );

        let days = present(&built);

        let names: Vec<&str> = days
            .first()
            .unwrap()
            .dossiers
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "zeta"]);
    }

    #[test]
    fn duplicate_day_headings_are_merged() {
        let first = date(2026, 9, 20);
        let built = input(
            vec![dossier("A", &[(first, "- first\n"), (first, "- second\n")])],
            &[],
        );

        let days = present(&built);

        assert_eq!(
            days.first().unwrap().dossiers.first().unwrap().1,
            vec!["- first", "- second"]
        );
    }

    #[test]
    fn the_links_section_is_not_part_of_the_entry_bullets() {
        let first = date(2026, 9, 20);
        let entry = "\
# 2026-09-20

## Notes
- [x] filed the ticket

## Worked on Dossiers
- [A](<../dossiers/A.md>)
";
        let built = input(
            vec![dossier("A", &[(first, "- did A\n")])],
            &[(first, entry)],
        );

        let days = present(&built);
        let day = days.first().unwrap();

        assert_eq!(day.entry, vec!["### Notes", "- [x] filed the ticket"]);
        assert_eq!(day.dossiers.len(), 1);
    }

    #[test]
    fn an_entry_prints_its_own_sections_one_level_deeper() {
        let first = date(2026, 9, 20);
        let entry = "\
# 2026-09-20

## Notes
- [ ] buy shampoo

## Worked on Tasks
- filed the ticket

## Worked on Dossiers
- [A](<../dossiers/A.md>)
";
        let built = input(
            vec![dossier("A", &[(first, "- did A\n")])],
            &[(first, entry)],
        );

        let days = present(&built);

        assert_eq!(
            days.first().unwrap().entry,
            vec![
                "### Notes",
                "- [ ] buy shampoo",
                "### Worked on Tasks",
                "- filed the ticket",
            ]
        );
    }

    #[test]
    fn an_entry_keeps_numbered_bullets_and_their_numbers() {
        let first = date(2026, 9, 20);
        let entry = "\
# 2026-09-20

## Notes
- [ ] buy shampoo
  1. [ ] the green one
  2. [x] the blue one
";
        let built = input(vec![], &[(first, entry)]);

        let days = days(&built);

        assert_eq!(
            days.first().unwrap().entry,
            vec![
                "### Notes",
                "- [ ] buy shampoo",
                "  1. [ ] the green one",
                "  2. [x] the blue one",
            ]
        );
    }

    #[test]
    fn an_entry_section_left_empty_is_not_printed() {
        let first = date(2026, 9, 20);
        let entry = "# 2026-09-20\n\n## Notes\n- [x] a task\n\n## Worked on Tasks\n- \n";
        let built = input(vec![], &[(first, entry)]);

        let days = present(&built);

        assert_eq!(
            days.first().unwrap().entry,
            vec!["### Notes", "- [x] a task"]
        );
    }

    #[test]
    fn a_nested_entry_section_keeps_its_parent() {
        let first = date(2026, 9, 20);
        let entry = "# 2026-09-20\n\n## Notes\n### Sub\n- [x] a task\n";
        let built = input(vec![], &[(first, entry)]);

        let days = present(&built);

        assert_eq!(
            days.first().unwrap().entry,
            vec!["### Notes", "#### Sub", "- [x] a task"]
        );
    }

    #[test]
    fn a_dossier_is_named_by_its_own_title() {
        let content = "# a::b\n- Creation date: 2026-09-19\n\n## Worklog\n";

        assert_eq!(dossier_title(content, "a_b"), "a::b");
    }

    #[test]
    fn a_dossier_title_drops_a_closing_hash_run() {
        assert_eq!(dossier_title("# a ##\n## Worklog\n", "a_b"), "a");
    }

    #[test]
    fn a_dossier_without_a_title_falls_back_to_its_file() {
        assert_eq!(dossier_title("## Worklog\n", "a_b"), "a_b");
        assert_eq!(dossier_title("# \n## Worklog\n", "a_b"), "a_b");
    }

    #[test]
    fn an_unfiltered_report_leaves_two_blank_lines_under_the_title() {
        let first = date(2026, 9, 20);
        let built = input(vec![dossier("A", &[(first, "- did A\n")])], &[]);

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.starts_with(
                "# Report from 2026-09-01 to 2026-09-30\n\n\n\
                 ## 2026-09-01 (Tuesday) to 2026-09-19 (Saturday)\n\
                 (No work logged over 19 days)\n"
            ),
            "{output:?}"
        );
    }

    #[test]
    fn filling_covers_every_day_through_the_end_and_no_further() {
        let built = input_between(
            date(2026, 9, 10),
            date(2026, 9, 12),
            vec![dossier("A", &[(date(2026, 9, 11), "- did A\n")])],
            &[],
        );

        let dates: Vec<NaiveDate> = filled(&built).iter().map(|day| day.date).collect();

        assert_eq!(
            dates,
            vec![date(2026, 9, 10), date(2026, 9, 11), date(2026, 9, 12)]
        );
        assert_eq!(present(&built).len(), 1);
    }

    #[test]
    fn filling_stops_at_the_fill_date() {
        let built = input(vec![dossier("A", &[(date(2026, 9, 5), "- did A\n")])], &[]);

        let dates: Vec<NaiveDate> = days(&built, Some(date(2026, 9, 10)))
            .iter()
            .map(|day| day.date)
            .collect();

        assert_eq!(dates.len(), 10);
        assert_eq!(dates.first(), Some(&date(2026, 9, 1)));
        assert_eq!(dates.last(), Some(&date(2026, 9, 10)));
        assert!(!dates.contains(&date(2026, 9, 11)));
    }

    #[test]
    fn a_single_quiet_day_is_named_without_a_count() {
        let built = input_between(
            date(2026, 9, 19),
            date(2026, 9, 21),
            vec![
                dossier("A", &[(date(2026, 9, 19), "- before\n")]),
                dossier("B", &[(date(2026, 9, 21), "- after\n")]),
            ],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains("## 2026-09-20 (Sunday)\n(No work logged)\n"),
            "{output}"
        );
        assert!(!output.contains("No work logged over"), "{output}");
    }

    #[test]
    fn a_filtered_single_gap_is_scoped_to_the_dossier() {
        let built = input_between(
            date(2026, 9, 19),
            date(2026, 9, 21),
            vec![dossier(
                "A",
                &[
                    (date(2026, 9, 19), "- before\n"),
                    (date(2026, 9, 21), "- after\n"),
                ],
            )],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            Some("A"),
            Palette::OFF,
        );

        assert!(
            output.contains("## 2026-09-20 (Sunday)\n(No work logged for this dossier)\n"),
            "{output}"
        );
        assert!(!output.contains("(No work logged)\n"), "{output}");
    }

    #[test]
    fn a_filtered_gap_run_is_scoped_to_the_dossier() {
        let built = input_between(
            date(2026, 9, 18),
            date(2026, 9, 22),
            vec![dossier(
                "A",
                &[
                    (date(2026, 9, 18), "- before\n"),
                    (date(2026, 9, 22), "- after\n"),
                ],
            )],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            Some("A"),
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2026-09-19 (Saturday) to 2026-09-21 (Monday)\n\
                 (No work logged for this dossier over 3 days)\n"
            ),
            "{output}"
        );
        assert!(!output.contains("(No work logged)\n"), "{output}");
    }

    #[test]
    fn consecutive_quiet_days_are_one_range_with_an_inclusive_count() {
        let built = input_between(
            date(2026, 9, 10),
            date(2026, 9, 15),
            vec![
                dossier("A", &[(date(2026, 9, 10), "- before\n")]),
                dossier("B", &[(date(2026, 9, 15), "- after\n")]),
            ],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2026-09-11 (Friday) to 2026-09-14 (Monday)\n\
                 (No work logged over 4 days)\n"
            ),
            "{output}"
        );
    }

    #[test]
    fn a_gap_can_start_and_end_the_period() {
        let built = input_between(
            date(2026, 9, 18),
            date(2026, 9, 22),
            vec![dossier("A", &[(date(2026, 9, 20), "- did A\n")])],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2026-09-18 (Friday) to 2026-09-19 (Saturday)\n\
                 (No work logged over 2 days)\n"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "## 2026-09-21 (Monday) to 2026-09-22 (Tuesday)\n\
                 (No work logged over 2 days)\n"
            ),
            "{output}"
        );
    }

    #[test]
    fn a_gap_counts_days_across_a_year_boundary() {
        let built = input_between(
            date(2026, 12, 30),
            date(2027, 1, 2),
            vec![
                dossier("A", &[(date(2026, 12, 30), "- before\n")]),
                dossier("B", &[(date(2027, 1, 2), "- after\n")]),
            ],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2026-12-31 (Thursday) to 2027-01-01 (Friday)\n\
                 (No work logged over 2 days)\n"
            ),
            "{output}"
        );
    }

    #[test]
    fn a_gap_counts_a_leap_day() {
        let built = input_between(
            date(2024, 2, 27),
            date(2024, 3, 2),
            vec![
                dossier("A", &[(date(2024, 2, 27), "- before\n")]),
                dossier("B", &[(date(2024, 3, 2), "- after\n")]),
            ],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2024-02-28 (Wednesday) to 2024-03-01 (Friday)\n\
                 (No work logged over 3 days)\n"
            ),
            "{output}"
        );
    }

    #[test]
    fn a_quiet_entry_day_joins_the_gap_around_it() {
        let built = input_between(
            date(2026, 9, 19),
            date(2026, 9, 22),
            vec![
                dossier("A", &[(date(2026, 9, 19), "- before\n")]),
                dossier("B", &[(date(2026, 9, 22), "- after\n")]),
            ],
            &[
                (date(2026, 9, 20), "# 2026-09-20\n\n## Notes\n- \n"),
                (date(2026, 9, 21), "# 2026-09-21\n\n## Notes\n- \n"),
            ],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(
            output.contains(
                "## 2026-09-20 (Sunday) to 2026-09-21 (Monday)\n\
                 (No work logged over 2 days)\n"
            ),
            "{output}"
        );
        assert!(!output.contains("(No work logged)\n"), "{output}");
    }

    #[test]
    fn a_coloured_gap_hues_the_heading_and_leaves_the_marker_plain() {
        let built = input_between(
            date(2026, 9, 19),
            date(2026, 9, 21),
            vec![
                dossier("A", &[(date(2026, 9, 19), "- before\n")]),
                dossier("B", &[(date(2026, 9, 21), "- after\n")]),
            ],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            None,
            Palette::ON,
        );

        assert!(
            output.contains("\x1b[1;36m## 2026-09-20 (Sunday)\x1b[0m"),
            "{output}"
        );
        assert!(output.contains("\n(No work logged)\n"), "{output}");
    }

    #[test]
    fn a_filtered_report_names_its_dossier_under_the_title() {
        let first = date(2026, 9, 20);
        let built = input_between(
            first,
            first,
            vec![dossier("A", &[(first, "- did A\n")])],
            &[],
        );

        let output = render(
            built.from,
            built.to,
            &filled(&built),
            &[],
            Some("a::b"),
            Palette::OFF,
        );

        assert!(
            output.starts_with(
                "# Report for 2026-09-20\n\nDossier: a::b\n\n\n## 2026-09-20 (Sunday)\n"
            ),
            "{output:?}"
        );
    }

    #[test]
    fn an_entry_alone_still_makes_a_day() {
        let first = date(2026, 9, 20);
        let built = input_between(
            first,
            first,
            vec![dossier("A", &[])],
            &[(first, "# 2026-09-20\n\n## Notes\n- \n")],
        );

        let days = filled(&built);

        assert_eq!(days.len(), 1);
        assert_eq!(days.first().unwrap().date, first);
        assert_eq!(days.first().unwrap().entry, Vec::<String>::new());
        assert_eq!(
            days.first().unwrap().dossiers,
            Vec::<(String, Vec<String>)>::new()
        );
        assert!(!has_work(&days));
    }

    #[test]
    fn a_worklog_heading_with_nothing_under_it_is_a_quiet_day() {
        let day = date(2026, 9, 20);
        let built = input_between(day, day, vec![dossier("A", &[(day, "")])], &[]);

        let days = filled(&built);

        assert_eq!(days.len(), 1);
        assert!(days.first().unwrap().entry.is_empty());
        assert!(days.first().unwrap().dossiers.is_empty());
        assert!(!has_work(&days));
    }

    #[test]
    fn a_present_only_view_drops_quiet_days() {
        let day = date(2026, 9, 20);
        let built = input_between(
            day,
            day,
            vec![dossier("A", &[(day, "")])],
            &[(day, "# 2026-09-20\n\n## Notes\n- \n")],
        );

        assert!(present(&built).is_empty());
    }

    #[test]
    fn an_entry_with_no_work_is_named_in_the_report() {
        let day = date(2026, 9, 20);
        let built = input_between(day, day, vec![], &[(day, "# 2026-09-20\n\n## Notes\n- \n")]);
        let days = filled(&built);

        let output = render(built.from, built.to, &days, &[], None, Palette::OFF);

        assert!(
            output.contains("## 2026-09-20 (Sunday)\n(No work logged)\n"),
            "{output}"
        );
    }

    #[test]
    fn a_worklog_day_without_an_entry_is_left_unremarked() {
        let first = date(2026, 9, 20);
        let built = input(vec![dossier("A", &[(first, "- did A\n")])], &[]);
        let days = present(&built);

        assert!(has_work(&days));
        let output = render(built.from, built.to, &days, &[], None, Palette::OFF);
        assert!(!output.contains("No work logged"), "{output}");
    }

    #[test]
    fn names_what_a_report_with_no_work_is_missing() {
        let from = date(2026, 9, 1);
        let to = date(2026, 9, 30);

        assert_eq!(
            nothing_to_report(from, to, false, false),
            "No entries found from 2026-09-01 to 2026-09-30"
        );
        assert_eq!(
            nothing_to_report(from, to, false, true),
            "All entries from 2026-09-01 to 2026-09-30 contain no work"
        );
        assert_eq!(
            nothing_to_report(from, from, false, false),
            "No entry found for 2026-09-01"
        );
        assert_eq!(
            nothing_to_report(from, from, false, true),
            "Entry found for 2026-09-01 but no work found"
        );
    }

    #[test]
    fn a_filtered_report_never_mentions_entries() {
        let from = date(2026, 9, 1);
        let to = date(2026, 9, 30);

        assert_eq!(
            nothing_to_report(from, to, true, true),
            "no work in the period 2026-09-01 to 2026-09-30"
        );
        assert_eq!(
            nothing_to_report(from, from, true, true),
            "no work in 2026-09-01"
        );
    }

    #[test]
    fn a_period_with_no_notes_at_all_has_no_work() {
        let built = input(vec![dossier("A", &[])], &[]);
        let days = filled(&built);

        assert_eq!(days.len(), 30);
        assert!(!has_work(&days));
    }

    #[test]
    fn days_outside_the_period_are_left_out() {
        let built = input(
            vec![dossier(
                "A",
                &[
                    (date(2026, 8, 31), "- before\n"),
                    (date(2026, 9, 10), "- inside\n"),
                    (date(2026, 10, 1), "- after\n"),
                ],
            )],
            &[],
        );

        let days = present(&built);

        assert_eq!(days.len(), 1);
        assert_eq!(days.first().unwrap().date, date(2026, 9, 10));
    }

    #[test]
    fn the_dossier_order_is_first_appearance() {
        let early = date(2026, 9, 10);
        let late = date(2026, 9, 11);
        let built = input(
            vec![
                dossier("A", &[(late, "- a\n")]),
                dossier("B", &[(early, "- b\n"), (late, "- b\n")]),
            ],
            &[],
        );

        let days = present(&built);

        assert_eq!(dossier_order(&days), vec!["B", "A"]);
    }

    #[test]
    fn renders_the_header_the_days_the_gaps_and_the_diffs() {
        let first = date(2026, 9, 20);
        let mut built = input(vec![dossier("A", &[(first, "- did A\n")])], &[]);
        built.from = date(2026, 9, 19);
        built.to = date(2026, 9, 21);
        let days = filled(&built);
        let diffs = vec![(
            "A".to_owned(),
            Changes::Diff("diff --git a/dossiers/A.md b/dossiers/A.md\n@@ -1 +1 @@\n".to_owned()),
        )];

        assert_eq!(
            render(built.from, built.to, &days, &diffs, None, Palette::OFF),
            "\
# Report from 2026-09-19 to 2026-09-21


## 2026-09-19 (Saturday)
(No work logged)


## 2026-09-20 (Sunday)

### A
- did A


## 2026-09-21 (Monday)
(No work logged)


## Git diff

### A
{{{ git diff
```diff
diff --git a/dossiers/A.md b/dossiers/A.md
@@ -1 +1 @@
```
}}}
"
        );
    }

    #[test]
    fn the_fence_outgrows_what_the_diff_could_close_it_with() {
        assert_eq!(fence_width("no backticks here\n"), 3);
        assert_eq!(fence_width("+```\n"), 3);
        assert_eq!(fence_width(" ```\n"), 4);
        assert_eq!(fence_width("   ``````\n"), 7);
        assert_eq!(fence_width("    ```\n"), 3);
        assert_eq!(fence_width("\t```\n"), 3);
    }

    #[test]
    fn a_diffs_own_fence_line_stays_inside_the_block() {
        let built = input(vec![dossier("A", &[(date(2026, 9, 20), "- did A\n")])], &[]);
        let days = present(&built);
        let body = String::from("diff --git a/A.md b/A.md\n@@ -1,3 +1,3 @@\n ```\n-old\n+new\n");
        let diffs = vec![("A".to_owned(), Changes::Diff(body))];

        let output = render(built.from, built.to, &days, &diffs, None, Palette::OFF);

        assert!(output.contains("````diff\n"), "{output}");
        assert!(output.contains("\n````\n}}}\n"), "{output}");
    }

    #[test]
    fn a_dossier_with_no_changes_says_so_under_its_heading() {
        let built = input(vec![dossier("A", &[(date(2026, 9, 20), "- did A\n")])], &[]);
        let days = present(&built);
        let diffs = vec![("A".to_owned(), Changes::None)];

        let output = render(built.from, built.to, &days, &diffs, None, Palette::OFF);

        assert!(
            output.contains("## Git diff\n\n### A\n(No git changes were found)\n"),
            "{output}"
        );
        assert!(!output.contains("{{{ git diff"), "{output}");
    }

    #[test]
    fn an_unreadable_diff_is_never_reported_as_no_changes() {
        let built = input(vec![dossier("A", &[(date(2026, 9, 20), "- did A\n")])], &[]);
        let days = present(&built);
        let diffs = vec![("A".to_owned(), Changes::Unavailable)];

        let output = render(built.from, built.to, &days, &diffs, None, Palette::OFF);

        assert!(
            output.contains("## Git diff\n\n### A\n(Git changes could not be read)\n"),
            "{output}"
        );
        assert!(!output.contains("No git changes were found"), "{output}");
        assert!(!output.contains("{{{ git diff"), "{output}");
    }

    #[test]
    fn an_empty_diff_list_prints_no_section_heading() {
        let built = input(vec![dossier("A", &[(date(2026, 9, 20), "- did A\n")])], &[]);
        let days = present(&built);

        let output = render(built.from, built.to, &days, &[], None, Palette::OFF);

        assert!(!output.contains("## Git diff"), "{output}");
    }

    #[test]
    fn carriage_returns_do_not_reach_the_output() {
        let first = date(2026, 9, 20);
        let entry = "# 2026-09-20\r\n\r\n## Notes\r\n- [ ] a task\r\n";
        let built = input(
            vec![dossier("A", &[(first, "- did A\r\n")])],
            &[(first, entry)],
        );

        let output = render(
            built.from,
            built.to,
            &present(&built),
            &[],
            None,
            Palette::OFF,
        );

        assert!(!output.contains('\r'), "{output:?}");
    }

    #[test]
    fn a_coloured_run_hues_the_structure_and_nothing_else() {
        let first = date(2026, 9, 20);
        let built = input(
            vec![dossier("A", &[(first, "- [ ] todo\n- [?] waiting\n")])],
            &[],
        );
        let days = present(&built);
        let diffs = vec![(
            "A".to_owned(),
            Changes::Diff("diff --git a/A.md b/A.md\n@@ -1 +1 @@\n".to_owned()),
        )];

        let output = render(built.from, built.to, &days, &diffs, None, Palette::ON);

        assert!(
            output.contains("\x1b[1;35m# Report from 2026-09-01 to 2026-09-30\x1b[0m"),
            "{output}"
        );
        assert!(
            output.contains("\x1b[1;36m## 2026-09-20 (Sunday)\x1b[0m"),
            "{output}"
        );
        assert!(output.contains("\x1b[1;36m## Git diff\x1b[0m"), "{output}");
        assert!(output.contains("\x1b[1;34m### A\x1b[0m"), "{output}");
        assert!(output.contains("\x1b[2m{{{ git diff\x1b[0m"), "{output}");
        assert!(output.contains("\x1b[2m```diff\x1b[0m"), "{output}");
        assert!(output.contains("\x1b[2m```\x1b[0m"), "{output}");
        assert!(output.contains("\x1b[2m}}}\x1b[0m"), "{output}");

        // The notes keep their markers exactly as written, and the diff body
        // is git's to paint.
        assert!(output.contains("- [ ] todo"), "{output}");
        assert!(output.contains("- [?] waiting"), "{output}");
        assert!(!output.contains("[34m[ ]"), "{output}");
        assert!(output.contains("diff --git a/A.md b/A.md"), "{output}");
    }

    #[test]
    fn colour_off_draws_the_report_as_plain_text() {
        let built = input(
            vec![dossier("A", &[(date(2026, 9, 20), "- [ ] todo\n")])],
            &[],
        );
        let days = present(&built);
        let diffs = vec![("A".to_owned(), Changes::None)];

        let output = render(built.from, built.to, &days, &diffs, None, Palette::OFF);

        assert!(!output.contains('\x1b'), "{output:?}");
    }
}
