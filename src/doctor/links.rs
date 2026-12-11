use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Component, Path};

use super::document::{BulletMarker, Document, Heading, Link};
use super::{Check, DOSSIERS_DIR, Finding, Parsed, Severity};

/// Check every local link in one note.
pub(super) fn check_links(
    note: &Parsed<'_>,
    skip_lines: &HashSet<usize>,
    lookup: &impl Fn(&Path) -> Option<bool>,
    findings: &mut Vec<Finding>,
) {
    for link in note.document.links() {
        if skip_lines.contains(&link.line) {
            continue;
        }

        if link.malformed {
            findings.push(Finding::new(
                note.path,
                link.line,
                Severity::Warning,
                Check::Link,
                "malformed link: the target or its closing parenthesis is missing",
            ));
            continue;
        }

        if link.target.trim().is_empty() {
            findings.push(Finding::new(
                note.path,
                link.line,
                Severity::Warning,
                Check::Link,
                "empty link target",
            ));
            continue;
        }

        check_label(note, link, findings);

        if !link.angle && link.target.chars().any(char::is_whitespace) {
            findings.push(Finding::new(
                note.path,
                link.line,
                Severity::Warning,
                Check::Link,
                "link target contains spaces; wrap it in <...>",
            ));
            continue;
        }

        let Some(target) = local_target(&link.target) else {
            continue;
        };
        let Some(parent) = note.path.parent() else {
            continue;
        };
        let resolved = parent.join(target);

        match lookup(&resolved) {
            None => findings.push(Finding::new(
                note.path,
                link.line,
                Severity::Warning,
                Check::Link,
                format!("link target '{}' does not exist", link.target),
            )),
            Some(false) => findings.push(Finding::new(
                note.path,
                link.line,
                Severity::Warning,
                Check::Link,
                format!("link target '{}' is not a file", link.target),
            )),
            Some(true) => {}
        }
    }
}

/// Warn about a label markdown does not read as the text it shows.
///
/// A label is text the reader sees, not a path: `[[1234] task]` is one link in
/// `CommonMark` but two in neovim, and a backtick or an unbalanced bracket ends
/// it everywhere. `bureau worklog` escapes the label it writes; a link written
/// by hand, or before that escaping, can still carry the bare text, and its
/// author is the one who can put the backslashes in.
fn check_label(note: &Parsed<'_>, link: &Link, findings: &mut Vec<Finding>) {
    if !crate::worklog::label_needs_escape(&link.label) {
        return;
    }

    findings.push(Finding::new(
        note.path,
        link.line,
        Severity::Warning,
        Check::Link,
        format!(
            "link label '{}' contains markdown syntax; escape each syntax character with a backslash",
            link.label
        ),
    ));
}

pub(super) fn entry_links(document: &Document, section: &Heading) -> Vec<String> {
    entry_dossier_links(document, section)
        .into_iter()
        .filter_map(|link| dossier_link_name(&link.target))
        .collect()
}

/// The dossier links in an entry section that the other commands would see.
///
/// `worklog::linked_dossiers` only reads `- ` bullets, so an entry link on a
/// `*` bullet or a prose line is not part of the day's index. Doctor has to
/// use the same rule or its two cross-link directions disagree with `report`.
pub(super) fn entry_dossier_links<'a>(document: &'a Document, section: &Heading) -> Vec<&'a Link> {
    let end = document.section_end(section);
    let bullet_lines: HashSet<usize> = document
        .bullets()
        .iter()
        .filter(|bullet| {
            bullet.marker == BulletMarker::Dash && bullet.line > section.line && bullet.line < end
        })
        .map(|bullet| bullet.line)
        .collect();

    document
        .links_between(section.line, end)
        .into_iter()
        .filter(|link| bullet_lines.contains(&link.line))
        .collect()
}

/// The dossier name a link in `## Worked on Dossiers` points at.
pub(super) fn dossier_link_name(target: &str) -> Option<String> {
    let target = local_target(target)?;
    let mut components = Path::new(target).components();

    if components.next() != Some(Component::ParentDir) {
        return None;
    }
    let Component::Normal(directory) = components.next()? else {
        return None;
    };
    if directory != OsStr::new(DOSSIERS_DIR) {
        return None;
    }
    let Component::Normal(file) = components.next()? else {
        return None;
    };
    if components.next().is_some() {
        return None;
    }

    Path::new(file)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

/// The relative part of a target, when the target is local.
fn local_target(target: &str) -> Option<&str> {
    let target = target.trim();

    if target.is_empty()
        || target.starts_with('#')
        || target.starts_with("//")
        || target.starts_with('/')
        || has_scheme(target)
    {
        return None;
    }

    let end = target.find(['#', '?']).unwrap_or(target.len());
    let target = target.get(..end)?;

    (!target.is_empty()).then_some(target)
}

/// Whether a link target starts with a URL scheme.
fn has_scheme(target: &str) -> bool {
    let mut characters = target.chars();
    let Some(first) = characters.next() else {
        return false;
    };

    if !first.is_ascii_alphabetic() {
        return false;
    }

    for character in characters {
        if character == ':' {
            return true;
        }
        if !(character.is_ascii_alphanumeric() || "+-.".contains(character)) {
            return false;
        }
    }

    false
}
