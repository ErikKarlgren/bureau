use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;

use super::document::{Bullet, BulletMarker};
use crate::tasks::State;

use super::{Check, Finding, Parsed, Severity};

/// Check the things that apply to every note.
pub(super) fn check_note(note: &Parsed<'_>, findings: &mut Vec<Finding>) {
    check_name(note, findings);
    check_encoding(note, findings);
    check_fence(note, findings);
    check_tasks(note, findings);
}

fn check_name(note: &Parsed<'_>, findings: &mut Vec<Finding>) {
    let Some(name) = note.path.file_name().and_then(OsStr::to_str) else {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Name,
            "file name is not valid UTF-8",
        ));
        return;
    };

    if !crate::dossier::is_portable_filename(name) {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Name,
            "file name is not portable to Windows",
        ));
    }

    check_name_a_link_cannot_carry(note, name, findings);
}

/// Warn about the characters a link to the file would read as something else.
///
/// `#` starts a fragment, and `%` starts a percent escape once two hex digits
/// follow it, so `a#b.md` is read as `a` with a fragment and `50%20off.md` as
/// `50 off.md`. `bureau` writes links from the file name and reads one back up
/// to its `#` or `?`, so a file named that way cannot be linked to at all, or
/// only by the readers that happen not to decode it. Renaming is the fix, and
/// saying so is the only useful thing a check can do.
fn check_name_a_link_cannot_carry(note: &Parsed<'_>, name: &str, findings: &mut Vec<Finding>) {
    if name.contains('#') {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Name,
            "file name contains '#', which a markdown link reads as the start of a fragment; rename the file to link to it",
        ));
    }

    if crate::dossier::has_percent_escape(name) {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Name,
            "file name contains '%', which a link reader decodes as a percent escape; rename the file to link to it",
        ));
    }
}

fn check_encoding(note: &Parsed<'_>, findings: &mut Vec<Finding>) {
    let contents = note.contents;

    if contents.starts_with('\u{feff}') {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Encoding,
            "file starts with a UTF-8 BOM",
        ));
    }

    let crlf = contents.matches("\r\n").count();
    let newlines = contents.matches('\n').count();
    let lone_lf = newlines.saturating_sub(crlf);

    if crlf > 0 && lone_lf > 0 {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Encoding,
            "file mixes CRLF and LF line endings",
        ));
    } else if crlf > 0 {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Encoding,
            "file uses CRLF line endings",
        ));
    }

    if !contents.is_empty() && !contents.ends_with('\n') {
        findings.push(Finding::new(
            note.path,
            1,
            Severity::Warning,
            Check::Encoding,
            "file does not end with a newline",
        ));
    }
}

fn check_fence(note: &Parsed<'_>, findings: &mut Vec<Finding>) {
    if let Some((line, column)) = note.document.unclosed_fence() {
        findings.push(
            Finding::new(
                note.path,
                line,
                Severity::Error,
                Check::Fence,
                "unclosed fenced code block",
            )
            .at_column(column),
        );
    }
}

fn check_tasks(note: &Parsed<'_>, findings: &mut Vec<Finding>) {
    for bullet in note.document.bullets() {
        // `---` is a thematic break (or a frontmatter delimiter), not a list
        // marker, even though the scanner reads it as a dash bullet.
        let rule = bullet.marker == BulletMarker::Dash
            && bullet.text.trim_end().len() >= 2
            && bullet
                .text
                .trim_end()
                .chars()
                .all(|character| character == '-');

        if matches!(bullet.marker, BulletMarker::Dash | BulletMarker::Ordered)
            && bullet.is_tight()
            && !rule
        {
            let prefix = &bullet.prefix;
            findings.push(
                Finding::new(
                    note.path,
                    bullet.line,
                    Severity::Warning,
                    Check::ListSpacing,
                    format!(
                        "list marker is missing its space; a Markdown reader shows this as text. Add a space after '{prefix}'"
                    ),
                )
                .at_column(bullet.column),
            );
        }

        match bullet.marker {
            // A dash and a number are the two list markers `bureau tasks`
            // reads, so their task markers are checked the same way.
            BulletMarker::Dash | BulletMarker::Ordered => check_task(note, bullet, findings),
            BulletMarker::Star | BulletMarker::Plus => {
                if crate::tasks::task_marker(&bullet.text).is_some()
                    || looks_like_invalid_marker(&bullet.text)
                {
                    findings.push(
                        Finding::new(
                            note.path,
                            bullet.line,
                            Severity::Warning,
                            Check::TaskBullet,
                            "task marker on a '*' or '+' bullet; bureau tasks only reads '-' and numbered bullets",
                        )
                        .at_column(bullet.column),
                    );
                }
            }
        }
    }
}

fn check_task(note: &Parsed<'_>, bullet: &Bullet, findings: &mut Vec<Finding>) {
    if let Some((state, text)) = crate::tasks::task_marker(&bullet.text) {
        if text.trim().is_empty() {
            let prefix = &bullet.prefix;
            let symbol = state.symbol();
            findings.push(
                Finding::new(
                    note.path,
                    bullet.line,
                    Severity::Warning,
                    Check::EmptyTask,
                    format!("empty task; bureau tasks lists it as '{prefix} [{symbol}]'"),
                )
                .at_column(bullet.column),
            );
        }
        return;
    }

    if looks_like_invalid_marker(&bullet.text) {
        findings.push(
            Finding::new(
                note.path,
                bullet.line,
                Severity::Warning,
                Check::TaskMarker,
                "not a recognised task marker; bureau tasks treats it as prose",
            )
            .at_column(bullet.column),
        );
    }
}

/// Check names that differ only by case in one directory.
pub(super) fn check_case_collisions<'a>(
    paths: impl Iterator<Item = &'a Path>,
    findings: &mut Vec<Finding>,
) {
    let mut groups: HashMap<String, Vec<&Path>> = HashMap::new();

    for path in paths {
        if let Some(name) = path.file_name().and_then(OsStr::to_str) {
            groups.entry(name.to_lowercase()).or_default().push(path);
        }
    }

    for paths in groups.values().filter(|paths| paths.len() > 1) {
        for (index, path) in paths.iter().enumerate() {
            let other = paths
                .iter()
                .enumerate()
                .find(|(other_index, _)| *other_index != index)
                .and_then(|(_, other)| other.file_name())
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());

            findings.push(Finding::new(
                path,
                1,
                Severity::Warning,
                Check::Name,
                format!("file name differs only by case from '{other}'"),
            ));
        }
    }
}

/// Whether a bullet starts with a bracket shape a task marker could use.
fn short_marker(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(|character: char| character.is_ascii_whitespace());
    let rest = text.strip_prefix('[')?;
    let close = rest.find(']')?;
    let content = rest.get(..close)?;

    (content.chars().count() <= 2).then_some(content)
}

/// Whether a bullet starts with something that looks like a mistyped task
/// marker.
fn looks_like_invalid_marker(text: &str) -> bool {
    let Some(content) = short_marker(text) else {
        return false;
    };

    let valid = content.chars().count() == 1
        && content
            .chars()
            .next()
            .and_then(State::from_symbol)
            .is_some();

    if valid {
        return false;
    }

    content
        .chars()
        .all(|character| character.is_whitespace() || "xXoO.?-!".contains(character))
}
