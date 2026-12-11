//! The text handling behind `bureau worklog`.
//!
//! Everything here is a pure function over strings, so the fiddly parts --
//! which dossiers match, where a bullet belongs, whether a link is already
//! there -- are tested without touching the filesystem.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;

/// Where a dossier keeps its worklog.
const WORKLOG_HEADING: &str = "## Worklog";

/// Where a daily entry links the dossiers it touched.
const LINKS_HEADING: &str = "## Worked on Dossiers";

/// How a `### date` heading is written.
const DATE_FORMAT: &str = "%Y-%m-%d";

/// A dossier's name: its file name without the extension.
#[must_use]
pub fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

/// The dossiers whose name contains `filter`, ignoring case.
#[must_use]
pub fn matching(dossiers: &[PathBuf], filter: &str) -> Vec<PathBuf> {
    let needle = filter.to_lowercase();
    dossiers
        .iter()
        .filter(|dossier| stem(dossier.as_path()).to_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// Whether `content` has a `## Worklog` section to add to.
#[must_use]
pub fn has_worklog(content: &str) -> bool {
    section(&to_lines(content), WORKLOG_HEADING).is_some()
}

/// Every `### date` block in a dossier's `## Worklog`, in document order.
///
/// Each block is the raw text between its heading and the next `###`, which is
/// what `bureau report` renders. A dossier without a worklog has none, and a
/// date that appears twice appears twice: merging repeated days is the
/// report's business, not this function's.
#[must_use]
pub fn worklog_days(content: &str) -> Vec<(NaiveDate, String)> {
    let lines = to_lines(content);
    let Some((heading, end)) = section(&lines, WORKLOG_HEADING) else {
        return Vec::new();
    };

    let mut days = Vec::new();
    let mut index = after(heading);

    while index < end {
        let Some(line) = lines.get(index) else {
            break;
        };

        if let Some(date) = heading_date(line) {
            let block_end = sub_section_end(&lines, after(index), end);
            let block = lines
                .get(after(index)..block_end)
                .unwrap_or_default()
                .concat();
            days.push((date, block));
            index = block_end;
        } else {
            index = after(index);
        }
    }

    days
}

/// Add `message` to the worklog in `content`, under `date`.
///
/// Returns `None` when there is no `## Worklog` section to add it to. A day
/// that already has a heading gains another bullet; a new day is inserted so
/// that the `###` headings stay in date order. Each day heading links to that
/// day's entry at `entry_link`; a day heading without that link is not a day
/// this function recognises.
#[must_use]
pub fn append_message(
    content: &str,
    date: NaiveDate,
    message: &str,
    entry_link: &str,
) -> Option<String> {
    let lines = to_lines(content);
    let (heading, end) = section(&lines, WORKLOG_HEADING)?;
    let first = after(heading);
    let bullet = format!("- {message}\n");
    let heading_line = day_heading_line(date, entry_link);

    let Some(day) = day_heading(&lines, first, end, date) else {
        let position = insertion_point(&lines, first, end, date);
        let mut block = Vec::new();
        if needs_blank_before(&lines, position) {
            block.push(String::from("\n"));
        }
        block.push(heading_line);
        block.push(bullet);
        if needs_blank_after(&lines, position) {
            block.push(String::from("\n"));
        }
        return Some(splice(&lines, position, &block));
    };

    // The new bullet goes after the last bullet of that day only, or straight
    // after the heading when the day has none yet.
    let start = after(day);
    let day_end = sub_section_end(&lines, start, end);
    let position = after_last_bullet(&lines, start, day_end);

    Some(splice(&lines, position, &[bullet]))
}

/// Link a dossier from the `## Worked on Dossiers` section of a daily entry.
///
/// Returns `None` when the entry already links to that dossier. An entry
/// without the section gets one at the end of the file.
///
/// The label is the dossier's name, which is user text: it goes through
/// [`escape_label`], so a name with markdown syntax in it -- `[1234] task` is
/// the common one -- is still one link, showing exactly the name, in every
/// reader.
#[must_use]
pub fn add_link(content: &str, label: &str, target: &str) -> Option<String> {
    let lines = to_lines(content);
    let link = format!("- [{}](<{target}>)\n", escape_label(label));

    let Some((heading, end)) = section(&lines, LINKS_HEADING) else {
        let mut block = Vec::new();
        if needs_blank_before(&lines, lines.len()) {
            block.push(String::from("\n"));
        }
        block.push(format!("{LINKS_HEADING}\n"));
        block.push(link);
        return Some(splice(&lines, lines.len(), &block));
    };

    let start = after(heading);
    let section_lines = lines.get(start..end);
    let linked = section_lines
        .is_some_and(|rest| rest.iter().any(|line| line.trim_end() == link.trim_end()));

    if linked {
        return None;
    }

    Some(splice(
        &lines,
        after_last_bullet(&lines, start, end),
        &[link],
    ))
}

/// The characters a markdown link label reads as syntax rather than as text.
///
/// `[` and `]` decide where the label ends, a backslash escapes whatever
/// follows it, and the rest open code or emphasis, or are read as HTML and
/// entities. Escaping them is the whole rule: everything else -- spaces,
/// punctuation, letters, any script -- is already just text.
const LABEL_SYNTAX: &[char] = &['\\', '`', '*', '_', '~', '[', ']', '<', '>', '&'];

/// Whether `character` has to be escaped to show up as itself in a label.
fn is_label_syntax(character: char) -> bool {
    LABEL_SYNTAX.contains(&character)
}

/// `label` with every character markdown would read as syntax escaped.
///
/// A dossier name is user text, and not every name is a safe label as it
/// stands: balanced brackets are legal `CommonMark` but not every editor
/// agrees, an unbalanced one ends the label early everywhere, a backtick opens
/// code, and a backslash escapes the character after it. A backslash in front
/// of each syntax character keeps the rendered label exactly the name.
#[must_use]
pub fn escape_label(label: &str) -> String {
    let mut escaped = String::with_capacity(label.len());

    for character in label.chars() {
        if is_label_syntax(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }

    escaped
}

/// Whether `label` has a character markdown would read as syntax.
///
/// This is the test `bureau doctor` puts to the labels already on disk: one
/// [`escape_label`] wrote passes, and one with bare syntax in it is left alone,
/// so it can read differently -- or not as a link at all -- in a stricter
/// reader. A backslash that is not followed by a syntax character counts as
/// bare too: it either disappears with the character it escapes, or stays as a
/// backslash the label was not written with.
#[must_use]
pub fn label_needs_escape(label: &str) -> bool {
    let mut characters = label.chars();

    while let Some(character) = characters.next() {
        if character != '\\' {
            if is_label_syntax(character) {
                return true;
            }
            continue;
        }

        match characters.next() {
            Some(next) if is_label_syntax(next) => {}
            Some(_) | None => return true,
        }
    }

    false
}

/// An entry's text with its `## Worked on Dossiers` section removed.
///
/// What is left is the day's own notes and tasks: the section is an index of
/// the dossiers that day touched, and a report prints those as `###` blocks of
/// their own rather than as bullets.
#[must_use]
pub fn without_links(content: &str) -> String {
    let lines = to_lines(content);
    let Some((heading, end)) = section(&lines, LINKS_HEADING) else {
        return content.to_owned();
    };

    let mut kept = String::new();
    for (index, line) in lines.iter().enumerate() {
        if (heading..end).contains(&index) {
            continue;
        }
        kept.push_str(line);
    }

    kept
}

/// The dossiers an entry links, in the order it links them.
///
/// A name is the linked file's stem, which is what a dossier heading uses, so
/// the report can match a link back to the dossier it points at.
#[must_use]
pub fn linked_dossiers(content: &str) -> Vec<String> {
    let lines = to_lines(content);
    let Some((heading, end)) = section(&lines, LINKS_HEADING) else {
        return Vec::new();
    };

    lines
        .get(after(heading)..end)
        .unwrap_or_default()
        .iter()
        .filter_map(|line| link_stem(line))
        .collect()
}

/// The file stem of a `- [label](<target>)` bullet, when that is what it is.
fn link_stem(line: &str) -> Option<String> {
    let text = line.trim_start().strip_prefix("- ")?;
    let target = text.split_once("](")?.1;
    let target = target.strip_prefix('<').unwrap_or(target);
    let end = target.find(['>', ')'])?;
    let name = target.get(..end)?;

    Path::new(name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

/// The content split into lines, each keeping its own line ending.
///
/// Joining these back together reproduces the input exactly, including a
/// missing final newline, which is what keeps the parts of a file we are not
/// editing byte-for-byte identical.
fn to_lines(content: &str) -> Vec<String> {
    content.split_inclusive('\n').map(str::to_owned).collect()
}

/// The heading line of a `## section`, and the line the section ends on.
fn section(lines: &[String], heading: &str) -> Option<(usize, usize)> {
    let start = lines.iter().position(|line| line.trim_end() == heading)?;
    let first = after(start);
    let end = lines
        .get(first..)
        .and_then(|rest| rest.iter().position(|line| is_section_heading(line)))
        .map_or(lines.len(), |offset| first.saturating_add(offset));

    Some((start, end))
}

/// Whether `line` opens a new `##` section.
fn is_section_heading(line: &str) -> bool {
    line.trim_end().starts_with("## ")
}

/// Whether `line` opens a `###` subsection, such as a day.
fn is_sub_heading(line: &str) -> bool {
    line.trim_end().starts_with("### ")
}

/// The end of the `###` subsection starting within `first..end`: the next
/// `###` heading, or `end` when there is none.
fn sub_section_end(lines: &[String], first: usize, end: usize) -> usize {
    lines
        .get(first..end)
        .and_then(|rest| rest.iter().position(|line| is_sub_heading(line)))
        .map_or(end, |offset| first.saturating_add(offset))
}

/// The date of a `### [2026-09-19](<…>)` line, when that is what the line is.
///
/// A bare `### 2026-09-19` is not a day any more: every day heading links to
/// its entry, so the reader can go from the dossier to the day it describes.
fn heading_date(line: &str) -> Option<NaiveDate> {
    let text = line.trim_end().strip_prefix("### ")?;
    let date = link_label(text)?;
    NaiveDate::parse_from_str(date, DATE_FORMAT).ok()
}

/// The heading a day gets: a link back to that day's daily entry.
fn day_heading_line(date: NaiveDate, entry_link: &str) -> String {
    format!("### [{date}](<{entry_link}>)\n")
}

/// The label of a `[label](target)` heading, when that is what it is.
fn link_label(text: &str) -> Option<&str> {
    let (label, after) = text.strip_prefix('[')?.split_once(']')?;
    let rest = after.strip_prefix('(')?;
    let (target, trailing) = rest.split_once(')')?;

    if !trailing.is_empty() || target.trim().is_empty() {
        return None;
    }

    Some(label)
}

/// The line of the `### date` heading within `first..end`.
fn day_heading(lines: &[String], first: usize, end: usize, date: NaiveDate) -> Option<usize> {
    lines
        .get(first..end)?
        .iter()
        .position(|line| heading_date(line) == Some(date))
        .map(|offset| first.saturating_add(offset))
}

/// Where a new `### date` block belongs within `first..end`: before the first
/// later day, or at the end of the section when there is none.
fn insertion_point(lines: &[String], first: usize, end: usize, date: NaiveDate) -> usize {
    lines
        .get(first..end)
        .and_then(|rest| {
            rest.iter()
                .position(|line| heading_date(line).is_some_and(|found| found > date))
        })
        .map_or(end, |offset| first.saturating_add(offset))
}

/// Whether inserting at `position` needs a blank line in front of it.
fn needs_blank_before(lines: &[String], position: usize) -> bool {
    position > 0
        && lines
            .get(position.saturating_sub(1))
            .is_some_and(|line| !line.trim().is_empty())
}

/// Whether inserting at `position` needs a blank line after it.
fn needs_blank_after(lines: &[String], position: usize) -> bool {
    lines
        .get(position)
        .is_some_and(|line| !line.trim().is_empty())
}

/// `lines` with `block` inserted before `position`.
fn splice(lines: &[String], position: usize, block: &[String]) -> String {
    let mut output = String::new();

    for (index, line) in lines.iter().enumerate() {
        if index == position {
            push_all(&mut output, block);
        }
        output.push_str(line);
    }

    if position >= lines.len() {
        // A file does not have to end with a newline, and `to_lines` preserves
        // that, so make sure the block cannot be glued onto the last line.
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        push_all(&mut output, block);
    }

    output
}

/// Append every line of `block` to `output`.
fn push_all(output: &mut String, block: &[String]) {
    for line in block {
        output.push_str(line);
    }
}

/// Where a new bullet belongs in `first..end`: after the last one already
/// there, or straight after the first line when there is none.
fn after_last_bullet(lines: &[String], first: usize, end: usize) -> usize {
    lines
        .get(first..end)
        .and_then(|rest| {
            rest.iter()
                .rposition(|line| line.trim_start().starts_with("- "))
        })
        .map_or(first, |offset| after(first.saturating_add(offset)))
}

/// One past `index`, spelled out because this crate denies bare arithmetic.
const fn after(index: usize) -> usize {
    index.saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn dossier(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    /// The link a dossier's day heading uses for `day`.
    fn entry_link(day: NaiveDate) -> String {
        format!("../entries/{day}.md")
    }

    /// `append_message` with the link a dossier would use.
    fn append(content: &str, day: NaiveDate, message: &str) -> Option<String> {
        append_message(content, day, message, &entry_link(day))
    }

    #[test]
    fn lines_round_trip() {
        assert_eq!(to_lines("a\nb").join(""), "a\nb");
        assert_eq!(to_lines("").join(""), "");
    }

    #[test]
    fn matching_ignores_case() {
        let dossiers = vec![
            dossier("1234 - refactor radius auth.md"),
            dossier("0007 - something else.md"),
        ];

        assert_eq!(
            matching(&dossiers, "REFACTOR"),
            vec![dossier("1234 - refactor radius auth.md")]
        );
    }

    #[test]
    fn an_ambiguous_filter_keeps_every_candidate() {
        let dossiers = vec![
            dossier("v10.1.23 - add documentation.md"),
            dossier("v10.1.23 - validation hotfixes.md"),
            dossier("0007 - something else.md"),
        ];

        assert_eq!(matching(&dossiers, "v10.1.23").len(), 2);
    }

    #[test]
    fn matching_only_looks_at_the_name() {
        let dossiers = vec![dossier("0007 - refactor.md")];

        assert_eq!(matching(&dossiers, "md"), Vec::<std::path::PathBuf>::new());
    }

    #[test]
    fn appends_to_an_existing_day_without_crossing_into_the_next_one() {
        let content = "\
# Fix a thing
## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- Did something

### [2024-02-16](<../entries/2024-02-16.md>)
- Later work
";
        let expected = "\
# Fix a thing
## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- Did something
- More work

### [2024-02-16](<../entries/2024-02-16.md>)
- Later work
";

        assert_eq!(
            append(content, date(2024, 2, 12), "More work").unwrap(),
            expected
        );
    }

    #[test]
    fn inserts_a_new_day_in_date_order() {
        let content = "\
## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- First

### [2024-02-20](<../entries/2024-02-20.md>)
- Last
";
        let expected = "\
## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- First

### [2024-02-16](<../entries/2024-02-16.md>)
- Middle

### [2024-02-20](<../entries/2024-02-20.md>)
- Last
";

        assert_eq!(
            append(content, date(2024, 2, 16), "Middle").unwrap(),
            expected
        );
    }

    #[test]
    fn appends_a_new_day_at_the_end_of_the_section() {
        let content = "## Worklog\n### [2024-02-12](<../entries/2024-02-12.md>)\n- First\n";
        let expected = "## Worklog\n### [2024-02-12](<../entries/2024-02-12.md>)\n- First\n\n### [2024-02-14](<../entries/2024-02-14.md>)\n- New\n";

        assert_eq!(append(content, date(2024, 2, 14), "New").unwrap(), expected);
    }

    #[test]
    fn starts_the_worklog_when_it_is_empty() {
        let content = "# Fix a thing\n## Worklog\n";
        let expected = "# Fix a thing\n## Worklog\n\n### [2024-02-13](<../entries/2024-02-13.md>)\n- First entry\n";

        assert_eq!(
            append(content, date(2024, 2, 13), "First entry").unwrap(),
            expected
        );
    }

    #[test]
    fn leaves_everything_outside_the_worklog_alone() {
        let content = "\
# Fix a thing
## Description
Words.

## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- Did something

## Notes
- A note
";
        let expected = "\
# Fix a thing
## Description
Words.

## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- Did something
- More

## Notes
- A note
";

        assert_eq!(
            append(content, date(2024, 2, 12), "More").unwrap(),
            expected
        );
    }

    #[test]
    fn a_dossier_without_a_worklog_is_reported() {
        let content = "# Fix a thing\n## Notes\n- nothing\n";

        assert!(append(content, date(2024, 2, 13), "Work").is_none());
    }

    #[test]
    fn links_a_dossier_from_the_entry() {
        let content = "# 2026-03-23\n\n## Notes\n- \n\n## Worked on Dossiers\n";
        let expected = "# 2026-03-23\n\n## Notes\n- \n\n## Worked on Dossiers\n- [1234](<../dossiers/1234.md>)\n";

        assert_eq!(
            add_link(content, "1234", "../dossiers/1234.md").unwrap(),
            expected
        );
    }

    #[test]
    fn linking_twice_changes_nothing() {
        let content = "# 2026-03-23\n\n## Worked on Dossiers\n";
        let once = add_link(content, "a", "../dossiers/a.md").unwrap();

        assert_eq!(
            once,
            "# 2026-03-23\n\n## Worked on Dossiers\n- [a](<../dossiers/a.md>)\n"
        );
        assert!(add_link(&once, "a", "../dossiers/a.md").is_none());
    }

    #[test]
    fn adds_the_section_when_the_entry_has_none() {
        let content = "# 2026-03-23\n\n## Notes\n- \n";
        let expected =
            "# 2026-03-23\n\n## Notes\n- \n\n## Worked on Dossiers\n- [a](<../dossiers/a.md>)\n";

        assert_eq!(
            add_link(content, "a", "../dossiers/a.md").unwrap(),
            expected
        );
    }

    #[test]
    fn spots_a_missing_worklog_section() {
        assert!(has_worklog("# Fix a thing\n## Worklog\n"));
        assert!(!has_worklog("# Fix a thing\n## Notes\n"));
    }

    #[test]
    fn adds_a_newline_when_the_worklog_does_not_end_with_one() {
        let content = "## Worklog\n### [2024-02-12](<../entries/2024-02-12.md>)\n- Did something";
        let expected = "## Worklog\n### [2024-02-12](<../entries/2024-02-12.md>)\n- Did something\n- More work\n";

        assert_eq!(
            append(content, date(2024, 2, 12), "More work").unwrap(),
            expected
        );
    }

    #[test]
    fn links_when_the_entry_does_not_end_with_a_newline() {
        let content = "# 2026-03-23\n\n## Worked on Dossiers";
        let expected = "# 2026-03-23\n\n## Worked on Dossiers\n- [a](<../dossiers/a.md>)\n";

        assert_eq!(
            add_link(content, "a", "../dossiers/a.md").unwrap(),
            expected
        );
    }

    #[test]
    fn keeps_the_links_together_when_another_section_follows() {
        let content = "\
## Worked on Dossiers
- [a](<../dossiers/a.md>)

## Notes
- A note
";
        let expected = "\
## Worked on Dossiers
- [a](<../dossiers/a.md>)
- [b](<../dossiers/b.md>)

## Notes
- A note
";

        assert_eq!(
            add_link(content, "b", "../dossiers/b.md").unwrap(),
            expected
        );
    }

    #[test]
    fn links_directly_under_an_empty_section() {
        let content = "## Worked on Dossiers\n\n## Notes\n";
        let expected = "## Worked on Dossiers\n- [a](<../dossiers/a.md>)\n\n## Notes\n";

        assert_eq!(
            add_link(content, "a", "../dossiers/a.md").unwrap(),
            expected
        );
    }

    #[test]
    fn a_label_with_markdown_syntax_is_escaped() {
        let content = "## Worked on Dossiers\n";
        let expected = "## Worked on Dossiers\n- [\\[1234\\] task](<../dossiers/[1234] task.md>)\n";

        assert_eq!(
            add_link(content, "[1234] task", "../dossiers/[1234] task.md").unwrap(),
            expected
        );
    }

    #[test]
    fn every_syntax_character_in_a_label_is_escaped() {
        let name = "a\\b`c*d_e~f[g]h<i>j&k";
        let escaped = "a\\\\b\\`c\\*d\\_e\\~f\\[g\\]h\\<i\\>j\\&k";

        assert_eq!(escape_label(name), escaped);
        assert!(!label_needs_escape(escaped), "{escaped}");
    }

    #[test]
    fn a_plain_name_is_a_plain_label() {
        for name in [
            "1234 - refactor radius auth",
            "Förstudie",
            "v10.1.23",
            "a b",
            "0007 - something else",
        ] {
            assert_eq!(escape_label(name), name);
            assert!(!label_needs_escape(name), "{name}");
        }
    }

    #[test]
    fn bare_syntax_in_a_label_needs_escaping() {
        for label in [
            "[1234] task",
            "1234] task",
            "1234[ task",
            "a`b",
            "a*b",
            "a_b",
            "a~b",
            "a<b",
            "a>b",
            "a&b",
            // A backslash before something it does not escape either loses
            // itself or stays as a backslash the name did not have.
            "a\\.b",
            "a\\",
        ] {
            assert!(label_needs_escape(label), "{label:?}");
        }
    }

    #[test]
    fn reads_dates_only_from_linked_headings() {
        assert_eq!(heading_date("### 2026-09-19\n"), None);
        assert_eq!(
            heading_date("### [2026-09-19](<../entries/2026-09-19.md>)\n"),
            Some(date(2026, 9, 19))
        );
        assert_eq!(heading_date("### [2026-09-19]\n"), None);
        assert_eq!(heading_date("### [2026-09-19]()\n"), None);
        assert_eq!(heading_date("### [2026-09-19]( )\n"), None);
        assert_eq!(
            heading_date("### [2026-09-19](<../entries/2026-09-19.md>) notes\n"),
            None
        );
        assert_eq!(heading_date("### Notes\n"), None);
    }

    #[test]
    fn a_bare_day_heading_is_ignored_when_the_day_is_logged_again() {
        let content = "## Worklog\n### 2026-09-19\n- killed 3 goblins\n";
        let expected = "## Worklog\n### 2026-09-19\n- killed 3 goblins\n\n### [2026-09-19](<../entries/2026-09-19.md>)\n- killed 4 goblins\n";

        assert_eq!(
            append(content, date(2026, 9, 19), "killed 4 goblins").unwrap(),
            expected
        );
    }

    #[test]
    fn appends_under_a_linked_day_heading_without_adding_another() {
        let content =
            "## Worklog\n### [2026-09-19](<../entries/2026-09-19.md>)\n- killed 3 goblins\n";
        let expected = "## Worklog\n### [2026-09-19](<../entries/2026-09-19.md>)\n- killed 3 goblins\n- killed 4 goblins\n";

        assert_eq!(
            append(content, date(2026, 9, 19), "killed 4 goblins").unwrap(),
            expected
        );
    }

    #[test]
    fn leaves_a_hand_written_day_link_alone() {
        let content = "## Worklog\n### [2026-09-19](<elsewhere.md>)\n- killed 3 goblins\n";
        let expected = "## Worklog\n### [2026-09-19](<elsewhere.md>)\n- killed 3 goblins\n- killed 4 goblins\n";

        assert_eq!(
            append(content, date(2026, 9, 19), "killed 4 goblins").unwrap(),
            expected
        );
    }

    #[test]
    fn reads_each_day_of_a_worklog() {
        let content = "\
## Worklog
### [2024-02-12](<../entries/2024-02-12.md>)
- Did something

### [2024-02-16](<../entries/2024-02-16.md>)
- Later work
";
        let days = worklog_days(content);

        assert_eq!(days.len(), 2);
        assert_eq!(days.first().unwrap().0, date(2024, 2, 12));
        assert_eq!(days.first().unwrap().1, "- Did something\n\n");
        assert_eq!(days.get(1).unwrap().0, date(2024, 2, 16));
        assert_eq!(days.get(1).unwrap().1, "- Later work\n");
    }

    #[test]
    fn a_repeated_day_is_returned_twice() {
        let content = "## Worklog\n### [2024-02-12](<../entries/2024-02-12.md>)\n- first\n### [2024-02-12](<../entries/2024-02-12.md>)\n- second\n";

        assert_eq!(worklog_days(content).len(), 2);
    }

    #[test]
    fn a_worklog_less_dossier_has_no_days() {
        assert_eq!(
            worklog_days("# A dossier\n## Notes\n- nothing\n"),
            Vec::new()
        );
    }

    #[test]
    fn removes_the_links_section_from_an_entry() {
        let content = "\
# 2026-03-23

## Notes
- [ ] a task

## Worked on Dossiers
- [a](<../dossiers/a.md>)
";

        assert_eq!(
            without_links(content),
            "# 2026-03-23\n\n## Notes\n- [ ] a task\n\n"
        );
        assert_eq!(without_links("# 2026-03-23\n"), "# 2026-03-23\n");
    }

    #[test]
    fn reads_linked_dossiers_in_order() {
        let content = "\
## Worked on Dossiers
- [1234 - refactor](<../dossiers/1234 - refactor.md>)
- [9820](<../dossiers/9820.md>)
- not a link
- [no target]()
";

        assert_eq!(
            linked_dossiers(content),
            vec!["1234 - refactor".to_owned(), "9820".to_owned()]
        );
    }
}
