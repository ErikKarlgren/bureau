use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use chrono::NaiveDate;

use super::*;

fn note(path: &str, contents: &str) -> Note {
    Note {
        path: PathBuf::from(path),
        contents: contents.to_owned(),
    }
}

fn entry(path: &str, date: NaiveDate, contents: &str) -> EntryNote {
    EntryNote {
        path: PathBuf::from(path),
        date,
        contents: contents.to_owned(),
    }
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn normalise(path: &Path) -> PathBuf {
    let mut normalised = PathBuf::new();

    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalised.pop();
            }
            Component::CurDir => {}
            other => normalised.push(other.as_os_str()),
        }
    }

    normalised
}

fn lookup(files: &[(&str, bool)]) -> impl Fn(&Path) -> Option<bool> {
    let files: HashMap<PathBuf, bool> = files
        .iter()
        .map(|(path, is_file)| (normalise(Path::new(path)), *is_file))
        .collect();

    move |path| files.get(&normalise(path)).copied()
}

fn findings(input: &Input, files: &[(&str, bool)]) -> Vec<Finding> {
    check(input, lookup(files))
}

fn messages(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| finding.message.clone())
        .collect()
}

#[test]
fn empty_tasks_and_bad_markers_are_warnings() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n- [ ]\n- [X] maybe\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|finding| finding.severity == Severity::Warning)
    );
    assert!(
        messages(&found)
            .iter()
            .any(|message| message.contains("empty task"))
    );
    assert!(
        messages(&found)
            .iter()
            .any(|message| message.contains("not a recognised"))
    );
}

#[test]
fn star_and_plus_tasks_are_warnings() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n* [ ] star\n+ [x] plus\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|finding| finding.message.contains("'*' or '+'"))
    );
}

#[test]
fn numbered_tasks_are_checked_like_dash_tasks() {
    // A numbered task is real work, so doctor reports the same problems it
    // reports for a dash task: an empty marker and an unrecognised symbol.
    // It is not reported as a task on a bullet `bureau tasks` cannot read.
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n1. [ ] \n2. [X] maybe\n3. [ ] tight\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        messages(&found)
            .iter()
            .any(|message| message.contains("empty task")),
        "{found:?}"
    );
    assert!(
        messages(&found)
            .iter()
            .any(|message| message.contains("not a recognised")),
        "{found:?}"
    );
    assert!(
        messages(&found)
            .iter()
            .all(|message| !message.contains("'*' or '+'")),
        "{found:?}"
    );
}

#[test]
fn tight_list_markers_are_spacing_warnings() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n---\n--- \n-message\n1.message\n-[x] done\n1.[ ] task\n- [ ] fine\n1. [ ] also fine\n1.5 million\n1.2.3 notes\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    // The four tight bullets warn; the spaced, decimal and thematic-break
    // lines do not.
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(
        found
            .iter()
            .all(|finding| finding.severity == Severity::Warning
                && finding.message.contains("missing its space")),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("after '-'")),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("after '1.'")),
        "{found:?}"
    );
}

#[test]
fn an_unclosed_fence_is_an_error() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n```\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("unclosed")),
        "{found:?}"
    );
}

#[test]
fn a_missing_worklog_is_an_error() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "# a\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("missing '## Worklog'")),
        "{found:?}"
    );
}

#[test]
fn a_bare_worklog_day_is_an_error() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n### 2026-09-20\n- did work\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("must link")),
        "{found:?}"
    );
}

#[test]
fn a_wrong_worklog_day_target_is_an_error() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n### [2026-09-20](<../entries/2026-09-19.md>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[("entries/2026-09-19.md", true)]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("expected")),
        "{found:?}"
    );
}

#[test]
fn an_entry_without_the_links_section_is_a_warning() {
    let input = Input {
        dossiers: Vec::new(),
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            "# 2026-09-20\n",
        )],
    };

    let found = findings(&input, &[]);

    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found
            .first()
            .is_some_and(|finding| finding.message.contains("bureau worklog"))
    );
}

#[test]
fn two_entry_names_that_mean_the_same_date_are_reported() {
    let input = Input {
        dossiers: Vec::new(),
        entries: vec![
            entry("entries/2026-9-2.md", date(2026, 9, 2), "# 2026-9-2\n"),
            entry("entries/2026-09-02.md", date(2026, 9, 2), "# 2026-09-02\n"),
        ],
    };

    let found = findings(&input, &[]);

    assert!(
        found.iter().any(|finding| {
            finding.severity == Severity::Error && finding.message.contains("also used")
        }),
        "{found:?}"
    );
}

#[test]
fn a_star_bullet_is_not_a_dossier_link() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/1.md",
            "## Worklog\n### [2026-09-20](<../entries/2026-09-20.md>)\n- did work\n",
        )],
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            "# 2026-09-20\n## Worked on Dossiers\n* [1](<../dossiers/1.md>)\n",
        )],
    };

    let found = findings(
        &input,
        &[("dossiers/1.md", true), ("entries/2026-09-20.md", true)],
    );

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("does not link it")),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("no worklog heading")),
        "{found:?}"
    );
}

#[test]
fn a_tab_after_the_dash_is_not_a_dossier_link() {
    // `worklog` only reads a literal `- ` bullet, so a tab after the dash is
    // not part of the day's index, whatever Markdown itself would do with it.
    let input = Input {
        dossiers: vec![note("dossiers/1.md", "## Worklog\n")],
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            "# 2026-09-20\n## Worked on Dossiers\n-\t[1](<../dossiers/1.md>)\n",
        )],
    };

    let found = findings(&input, &[("dossiers/1.md", true)]);

    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_dossier_worklog_day_requires_the_entry_to_link_back() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/1.md",
            "## Worklog\n### [2026-09-20](<../entries/2026-09-20.md>)\n- did work\n",
        )],
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            "# 2026-09-20\n## Worked on Dossiers\n- [2](<../dossiers/2.md>)\n",
        )],
    };

    let found = findings(
        &input,
        &[("dossiers/2.md", true), ("entries/2026-09-20.md", true)],
    );

    assert!(
        found.iter().any(|finding| {
            finding.message.contains("does not link it")
                && finding.path.as_path() == Path::new("entries/2026-09-20.md")
        }),
        "{found:?}"
    );
}

#[test]
fn an_entry_link_requires_a_worklog_day() {
    let input = Input {
        dossiers: vec![note("dossiers/1.md", "## Worklog\n")],
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            "# 2026-09-20\n## Worked on Dossiers\n- [1](<../dossiers/1.md>)\n",
        )],
    };

    let found = findings(&input, &[("dossiers/1.md", true)]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("no worklog heading")),
        "{found:?}"
    );
}

#[test]
fn a_broken_relative_link_is_a_warning() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- [missing](<../missing.md>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("does not exist")),
        "{found:?}"
    );
}

#[test]
fn a_link_to_a_directory_is_a_warning() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- [directory](<../dossiers>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[("dossiers", false)]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("is not a file")),
        "{found:?}"
    );
}

#[test]
fn non_portable_names_are_warnings() {
    let input = Input {
        dossiers: vec![note("dossiers/NUL.md", "## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("not portable")),
        "{found:?}"
    );
}

#[test]
fn case_collisions_are_warnings() {
    let input = Input {
        dossiers: vec![
            note("dossiers/A.md", "## Worklog\n"),
            note("dossiers/a.md", "## Worklog\n"),
        ],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert_eq!(
        found
            .iter()
            .filter(|finding| finding.message.contains("differs only by case"))
            .count(),
        2,
        "{found:?}"
    );
}

#[test]
fn line_endings_and_bom_are_warnings() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "\u{feff}# a\r\n## Worklog\r\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found.iter().any(|finding| finding.message.contains("BOM")),
        "{found:?}"
    );
    assert!(
        found.iter().any(|finding| finding.message.contains("CRLF")),
        "{found:?}"
    );
}

#[test]
fn a_task_marker_without_a_space_after_the_dash_is_still_seen() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n-[ ]\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("empty task")),
        "{found:?}"
    );
}

#[test]
fn a_link_with_spaces_needs_angle_brackets() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- [file](<../my file.md>)\n- [file](<../my file.md>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[("my file.md", true)]);

    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("contains spaces")),
        "{found:?}"
    );
}

#[test]
fn a_space_in_an_unwrapped_target_is_reported() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n- [file](my file.md)\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[("my file.md", true)]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("contains spaces")),
        "{found:?}"
    );
}

#[test]
fn a_spaced_target_is_reported_once() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- [file](missing file.md)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("contains spaces")),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("does not exist")),
        "{found:?}"
    );
}

#[test]
fn a_malformed_link_is_reported() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n- [file](<../file.md>\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("malformed link")),
        "{found:?}"
    );
}

#[test]
fn a_duplicate_worklog_section_is_an_error() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n## Worklog\n- [ ]\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("duplicate '## Worklog'")),
        "{found:?}"
    );
}

#[test]
fn a_closed_fence_hides_a_task() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n```\n- [ ] not a task\n```\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("empty task")),
        "{found:?}"
    );
}

#[test]
fn a_forbidden_character_is_not_portable() {
    let input = Input {
        dossiers: vec![note("dossiers/a:b.md", "## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("not portable")),
        "{found:?}"
    );
}

#[test]
fn a_missing_final_newline_is_a_warning() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("does not end with a newline")),
        "{found:?}"
    );
}

#[test]
fn a_hash_in_a_file_name_is_a_warning() {
    let input = Input {
        dossiers: vec![note("dossiers/a#b.md", "## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("start of a fragment")),
        "{found:?}"
    );
}

#[test]
fn a_percent_in_a_file_name_is_a_warning() {
    let input = Input {
        dossiers: vec![note("dossiers/50%20off.md", "## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("percent escape")),
        "{found:?}"
    );
}

#[test]
fn a_percent_that_is_not_an_escape_is_not_a_warning() {
    // `100%.md` is reached by a link to `100%.md`: no decoder reads `%.` as an
    // escape, so there is nothing to rename.
    let input = Input {
        dossiers: vec![note("dossiers/100%.md", "## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);

    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("percent escape")),
        "{found:?}"
    );
}

/// A dossier named `[1234] task`, and an entry linking it with `label`.
fn a_dossier_named_with_brackets(label: &str) -> Input {
    Input {
        dossiers: vec![note(
            "dossiers/[1234] task.md",
            "# [1234] task\n\n## Worklog\n### [2026-09-20](<../entries/2026-09-20.md>)\n- did work\n",
        )],
        entries: vec![entry(
            "entries/2026-09-20.md",
            date(2026, 9, 20),
            &format!("# 2026-09-20\n\n## Worked on Dossiers\n- {label}\n"),
        )],
    }
}

/// The two files [`a_dossier_named_with_brackets`] mentions, both present.
fn a_dossier_named_with_brackets_files() -> Vec<(&'static str, bool)> {
    vec![
        ("dossiers/[1234] task.md", true),
        ("entries/2026-09-20.md", true),
    ]
}

#[test]
fn an_unescaped_link_label_is_a_warning() {
    let input = a_dossier_named_with_brackets("[[1234] task](<../dossiers/[1234] task.md>)");
    let found = findings(&input, &a_dossier_named_with_brackets_files());

    let warning = found
        .iter()
        .find(|finding| finding.message.contains("escape each syntax character"))
        .unwrap();

    assert_eq!(warning.line, 4);
    assert_eq!(warning.severity, Severity::Warning);
}

#[test]
fn an_escaped_link_label_is_not_a_warning() {
    let input = a_dossier_named_with_brackets("[\\[1234\\] task](<../dossiers/[1234] task.md>)");
    let found = findings(&input, &a_dossier_named_with_brackets_files());

    assert!(
        found
            .iter()
            .all(|finding| !finding.message.contains("escape each syntax character")),
        "{found:?}"
    );
}

#[test]
fn a_label_with_syntax_outside_the_entry_is_a_warning_too() {
    // Not just the entry's index: doctor is there to keep the links in the
    // whole repository working, and a bracketed name pasted into a dossier is
    // as broken there as it is in an entry.
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- see [[1234] task](<../dossiers/[1234] task.md>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[("dossiers/[1234] task.md", true)]);

    assert!(
        found
            .iter()
            .any(|finding| finding.message.contains("escape each syntax character")),
        "{found:?}"
    );
}

#[test]
fn task_findings_point_at_the_list_marker() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n  - [ ]\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);
    let empty = found
        .iter()
        .find(|finding| finding.message.contains("empty task"))
        .expect("the empty task should be reported");

    assert_eq!((empty.line, empty.column), (2, 3));
}

#[test]
fn link_findings_point_at_the_opening_bracket() {
    let input = Input {
        dossiers: vec![note(
            "dossiers/a.md",
            "## Worklog\n- [missing](<../missing.md>)\n",
        )],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);
    let link = found
        .iter()
        .find(|finding| finding.message.contains("does not exist"))
        .expect("the broken link should be reported");

    assert_eq!((link.line, link.column), (2, 3));
}

#[test]
fn an_unclosed_fence_points_at_the_fence() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n  ```\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);
    let fence = found
        .iter()
        .find(|finding| finding.message.contains("unclosed"))
        .expect("the fence should be reported");

    assert_eq!((fence.line, fence.column), (2, 3));
}

#[test]
fn a_day_heading_points_at_its_hash() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "## Worklog\n  ### 2026-09-20\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);
    let day = found
        .iter()
        .find(|finding| finding.message.contains("must start at the beginning"))
        .expect("the indented day heading should be reported");

    assert_eq!((day.line, day.column), (2, 3));
}

#[test]
fn a_whole_file_finding_starts_at_column_one() {
    let input = Input {
        dossiers: vec![note("dossiers/a.md", "\u{feff}## Worklog\n")],
        entries: Vec::new(),
    };

    let found = findings(&input, &[]);
    let bom = found
        .iter()
        .find(|finding| finding.message.contains("BOM"))
        .expect("the BOM should be reported");

    assert_eq!((bom.line, bom.column), (1, 1));
}

#[test]
fn findings_sort_by_path_line_then_column() {
    let mut found = vec![
        Finding::new(Path::new("b.md"), 2, Severity::Warning, Check::Link, "b"),
        Finding::new(
            Path::new("a.md"),
            2,
            Severity::Warning,
            Check::TaskMarker,
            "later",
        )
        .at_column(5),
        Finding::new(
            Path::new("a.md"),
            2,
            Severity::Warning,
            Check::Link,
            "earlier",
        )
        .at_column(2),
        Finding::new(
            Path::new("a.md"),
            1,
            Severity::Warning,
            Check::Link,
            "first",
        ),
    ];

    sort(&mut found);

    assert_eq!(messages(&found), vec!["first", "earlier", "later", "b"]);
}
