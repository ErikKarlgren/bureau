//! The little bit of `git` that bureau needs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, bail};
use chrono::{DateTime, Local, NaiveDate};

use crate::Result;

/// The root of the repository bureau was run from.
///
/// # Errors
///
/// Fails when the current directory is not inside a git repository, or when
/// `git` itself cannot be run.
pub fn toplevel() -> Result<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("not inside a git repository: {}", stderr(&output));
    }

    let path = String::from_utf8(output.stdout).context("git returned a path that is not UTF-8")?;
    Ok(PathBuf::from(path.trim_end()))
}

/// The root of the repository containing `start`, or `None` when there is no
/// repository to find.
///
/// This asks git rather than looking for a `.git` directory: a linked worktree
/// and a submodule both use a `.git` *file*, `GIT_DIR` and `GIT_WORK_TREE` can
/// point elsewhere, and a directory can sit inside an enclosing repository
/// without holding a `.git` of its own.
///
/// # Errors
///
/// Fails when `git` cannot be run, when the path is a bare repository or the
/// `.git` directory itself, or when git finds something it cannot read.
pub fn discover(start: &Path) -> Result<Option<PathBuf>> {
    let output = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(start)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        // A plain directory that is not a repository is the normal case. A
        // `.git` in the ancestry but a failing `rev-parse` is not: git is
        // refusing to read a repository it can see, and initializing over it
        // would be worse than stopping.
        if has_git_directory(start) {
            bail!(
                "git could not read the repository here: {}",
                stderr(&output)
            );
        }
        return Ok(None);
    }

    if String::from_utf8_lossy(&output.stdout).trim() != "true" {
        if rev_parse_bool(start, "--is-bare-repository")? {
            bail!("bureau needs a working tree, not a bare repository");
        }
        if rev_parse_bool(start, "--is-inside-git-dir")? {
            bail!("bureau needs a working tree, not the .git directory");
        }
        bail!("bureau needs a working tree");
    }

    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(start)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git rev-parse --show-toplevel failed: {}", stderr(&output));
    }

    let path = String::from_utf8(output.stdout).context("git returned a path that is not UTF-8")?;
    Ok(Some(PathBuf::from(path.trim_end())))
}

/// Whether `start` or one of its parents holds a `.git`.
///
/// Only used to tell "not a repository" from "a repository git will not read"
/// when `rev-parse` fails; discovery itself never relies on this.
fn has_git_directory(start: &Path) -> bool {
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());

    start
        .ancestors()
        .any(|directory| directory.join(".git").exists())
}

/// One of git's boolean `rev-parse` answers.
fn rev_parse_bool(start: &Path, flag: &str) -> Result<bool> {
    let output = Command::new("git")
        .args(["rev-parse", flag])
        .current_dir(start)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git rev-parse {flag} failed: {}", stderr(&output));
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim() == "true")
}

/// Create a repository at `root`, if there is not one already.
///
/// # Errors
///
/// Fails when `git init` cannot be run or exits with an error.
pub fn init(root: &Path) -> Result<()> {
    let output = Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git init failed: {}", stderr(&output));
    }

    Ok(())
}

/// The effective value of `key`, or `None` when it is not set.
///
/// # Errors
///
/// Fails when `git` cannot be run or exits with an error other than "not set".
pub fn config_get(root: &Path, key: &str) -> Result<Option<String>> {
    let output = Command::new("git")
        .args(["config", "--get", key])
        .current_dir(root)
        .output()
        .context("could not run git")?;

    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_owned(),
        )),
        Some(1) => Ok(None),
        _ => bail!("git config --get {key} failed: {}", stderr(&output)),
    }
}

/// Set a repository-local `key` to `value`.
///
/// # Errors
///
/// Fails when `git` cannot be run or exits with an error.
pub fn config_set(root: &Path, key: &str, value: &str) -> Result<()> {
    let output = Command::new("git")
        .args(["config", "--local", "--replace-all", key, value])
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git config {key} failed: {}", stderr(&output));
    }

    Ok(())
}

/// Git's major and minor version, for the few settings that depend on it.
///
/// A version that cannot be read is reported as `(0, 0)`, which selects the
/// older, safer setting.
///
/// # Errors
///
/// Fails when `git --version` cannot be run or exits with an error.
pub fn version(root: &Path) -> Result<(u32, u32)> {
    let output = Command::new("git")
        .arg("--version")
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git --version failed: {}", stderr(&output));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.split_whitespace().nth(2).unwrap_or_default();
    let mut parts = version.split('.');
    let major: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);

    Ok((major, minor))
}

/// Stage and commit the given files, leaving any other staged changes alone.
///
/// `root` is the repository root the paths belong to; git is run there so an
/// absolute path in `paths` is inside the repository git sees.
///
/// # Errors
///
/// Fails when `git add` or `git commit` exits with an error. The message
/// carries git's own explanation.
pub fn commit(root: &Path, paths: &[&Path], message: &str) -> Result<()> {
    commit_with(root, paths, message, false)
}

/// Stage and commit files that the repository's ignore rules would skip.
///
/// `bureau init` asks before it creates a file, so a globally ignored
/// `.nvim.lua` is still something the user asked for. Everything else uses
/// [`commit`], which leaves ignored paths alone.
///
/// # Errors
///
/// Fails in the same cases as [`commit`].
pub fn commit_force(root: &Path, paths: &[&Path], message: &str) -> Result<()> {
    commit_with(root, paths, message, true)
}

/// The shared body of [`commit`] and [`commit_force`].
fn commit_with(root: &Path, paths: &[&Path], message: &str, force: bool) -> Result<()> {
    let mut add = Command::new("git");
    add.arg("add");
    if force {
        add.arg("-f");
    }
    let added = add
        .args(paths)
        .current_dir(root)
        .output()
        .context("could not run git")?;
    if !added.status.success() {
        bail!("git add failed: {}", stderr(&added));
    }

    let committed = Command::new("git")
        .args(["commit", "--only", "-m", message])
        .args(paths)
        .current_dir(root)
        .output()
        .context("could not run git")?;
    if !committed.status.success() {
        bail!("git commit failed: {}", stderr(&committed));
    }

    Ok(())
}

/// The title of a commit about one file: `<action>: <file stem>`.
///
/// The directory and the `.md` extension are left out, so a dossier titled
/// `dossiers/1234 - foo.md` is committed as `new dossier: 1234 - foo` or
/// `worklog: 1234 - foo`.
#[must_use]
pub fn commit_title(action: &str, path: &Path) -> String {
    let stem = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());

    format!("{action}: {stem}")
}

/// Whatever git had to say for itself, for use in an error message.
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// The settings pinned on every `git diff`, so the bytes a report prints do not
/// depend on a user's own configuration.
///
/// `.gitattributes` is still read: a `diff` driver selected there can change
/// hunk headers. `bureau init` writes `*.md diff=markdown` for exactly that
/// reason and says so in the generated file.
///
/// `-c` has to come before the subcommand, and each of these is a setting that
/// changes the output or runs somebody's tool if it is left alone.
const PINNED: [&str; 12] = [
    "diff.algorithm=histogram",
    "diff.renames=true",
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "diff.wsErrorHighlight=none",
    "color.moved=false",
    "color.diff.meta=bold",
    "color.diff.frag=bold",
    "color.diff.old=red",
    "color.diff.new=green",
    "color.diff.func=",
    "core.quotepath=false",
];

/// `path` as git names it: relative to the repository root.
///
/// Git echoes a path in a diff header relative to the root whatever form the
/// pathspec took, and [`last_commits`] reports the paths `git log` hands back,
/// which are relative too. A caller that found a dossier through
/// `sources::read_markdown` holds an absolute path, so it needs this to look
/// either one up.
///
/// A path that is already relative, or that lies outside the root, is returned
/// unchanged: git will simply not match it, which is the same answer the old
/// per-path calls gave.
#[must_use]
pub fn relative<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

/// The name git gives `path`: relative to `root`, with `/` for every separator.
///
/// Git prints every path it reports this way on every platform, so a map keyed
/// by anything else misses on Windows, where an OS path's separators are
/// backslashes. This is the name to use both as a pathspec and as a lookup key.
///
/// # Errors
///
/// Fails when the relative path is not UTF-8, which git could not name either.
pub fn relative_name(root: &Path, path: &Path) -> Result<String> {
    let name = relative(root, path)
        .to_str()
        .with_context(|| format!("'{}' is not a UTF-8 path", path.display()))?;

    Ok(name.replace(std::path::MAIN_SEPARATOR, "/"))
}

/// The commit `HEAD` points at, or `None` when the repository has no commits.
///
/// An unborn `HEAD` is not an error: a fresh repository simply has no history.
///
/// # Errors
///
/// Fails when `git` cannot be run, or when it fails for a reason other than an
/// unborn `HEAD`.
pub fn head(root: &Path) -> Result<Option<String>> {
    let output = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .current_dir(root)
        .output()
        .context("could not run git")?;

    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        )),
        Some(1) => Ok(None),
        _ => bail!("git rev-parse failed: {}", stderr(&output)),
    }
}

/// Whether the repository has a commit to compare against.
///
/// # Errors
///
/// Fails when `git` cannot be run.
pub fn has_head(root: &Path) -> Result<bool> {
    Ok(head(root)?.is_some())
}

/// Whether the repository tracks at least one `.md` file directly under any of
/// `directories`.
///
/// A report is about the notes git knows. An untracked dossier or entry has no
/// history to diff, and a repository with nothing tracked under the notes
/// directories is not a notes repository, even if files happen to sit in the
/// working tree.
///
/// # Errors
///
/// Fails when `git` cannot be run, or when `git ls-files` fails.
pub fn has_tracked_markdown(root: &Path, directories: &[&str]) -> Result<bool> {
    let mut command = Command::new("git");
    command.args(["ls-files", "--"]);
    for directory in directories {
        // `glob` keeps `*` from crossing a `/`, so this matches the direct
        // children that `sources::markdown_paths` reads and nothing deeper.
        command.arg(format!(":(glob){directory}/*.md"));
    }

    let output = command
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git ls-files failed: {}", stderr(&output));
    }

    Ok(!output.stdout.is_empty())
}

/// Whether `path` has uncommitted changes that git can see against `HEAD`.
///
/// This looks at tracked content only: an untracked path has no diff against
/// `HEAD`, which is the question a preview of a dossier's changes asks.
///
/// # Errors
///
/// Fails when `git` cannot be run, or when the diff cannot be produced.
pub fn has_changes(root: &Path, path: &Path) -> Result<bool> {
    if !has_head(root)? {
        return Ok(false);
    }

    let mut command = pinned_diff(root);
    command.args(["--quiet", "HEAD", "--"]).arg(path);

    let output = command.output().context("could not run git")?;

    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => bail!("git diff failed: {}", stderr(&output)),
    }
}

/// Whether `path` has any uncommitted change, an untracked file included.
///
/// What `bureau worklog` asks before deciding whether an existing entry needs
/// its own `update entry` commit.
///
/// # Errors
///
/// Fails when `git` cannot be run, or when the status cannot be read.
pub fn is_dirty(root: &Path, path: &Path) -> Result<bool> {
    let output = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all", "--"])
        .arg(path)
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git status failed: {}", stderr(&output));
    }

    Ok(!output.stdout.is_empty())
}

/// The author date of every line of `path` at `HEAD`.
///
/// The date is the one git blames the current line on: `author-time` from
/// `git blame --line-porcelain`, converted to the machine's local calendar. Lines
/// git cannot attribute are `None`; the vector is indexed by the 0-based line
/// number, so a task at line 12 reads `dates.get(11)`.
///
/// `-w` keeps a whitespace-only edit from resetting a line's age, which is the
/// difference between "the task was rewritten" and "the file was reindented".
/// The caller decides whether a dossier is safe to blame at all: an untracked,
/// unborn or dirty note has no stable history to ask about.
///
/// # Errors
///
/// Fails when `git` cannot be run, when it cannot read the path's history, or
/// when the output cannot be parsed.
pub fn blame_dates(root: &Path, path: &Path) -> Result<Vec<Option<NaiveDate>>> {
    let output = Command::new("git")
        .arg("--no-pager")
        .args(["blame", "--line-porcelain", "-w", "--"])
        .arg(relative(root, path))
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git blame failed: {}", stderr(&output));
    }

    parse_blame(&output.stdout)
}

/// Read `git blame --line-porcelain` output into one author date per current line.
///
/// A group starts with `<sha> <orig> <final> <count>` and carries the commit
/// metadata before its first line. The lines after it each repeat
/// `<sha> <orig> <final>` without metadata, so the date read from the group's
/// `author-time` is kept until the next group starts. Content lines start with
/// a tab and are skipped; a line git blames can be empty, so its content says
/// nothing about the position.
fn parse_blame(bytes: &[u8]) -> Result<Vec<Option<NaiveDate>>> {
    let text = std::str::from_utf8(bytes).context("git blame returned output that is not UTF-8")?;
    let mut dates: Vec<Option<NaiveDate>> = Vec::new();
    let mut pending: Option<usize> = None;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');

        if line.starts_with('\t') {
            continue;
        }

        if let Some(value) = line.strip_prefix("author-time ") {
            let seconds: i64 = value
                .trim()
                .parse()
                .with_context(|| format!("git blame returned an invalid author time: {value}"))?;
            let date = DateTime::from_timestamp(seconds, 0)
                .map(|moment| moment.with_timezone(&Local).date_naive());

            if let Some(number) = pending.take() {
                assign_date(&mut dates, number, date);
            }
            continue;
        }

        let mut fields = line.split(' ');
        let Some(commit) = fields.next() else {
            continue;
        };
        let Some(original) = fields.next() else {
            continue;
        };
        let Some(final_line) = fields.next() else {
            continue;
        };

        // A record's first field is the object name (`^` marks a boundary
        // commit); a metadata keyword such as `summary` or `author` is never
        // hex, so its arbitrary text cannot be read as a line record.
        let commit = commit.strip_prefix('^').unwrap_or(commit);
        if !is_object_name(commit) {
            continue;
        }

        // The second field is a line number. Keeping the header's final line
        // pending until its `author-time` is read is what makes the order of
        // the metadata irrelevant, and what makes a repeated commit's date
        // its own rather than the previous group's.
        if !original.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }

        let Ok(number) = final_line.parse::<usize>() else {
            continue;
        };

        pending = Some(number);
    }

    Ok(dates)
}

/// Whether `value` has the shape of a full git object name.
///
/// A repository with SHA-256 object format uses 64 hex characters; the usual
/// SHA-1 uses 40. Porcelain never abbreviates the name.
fn is_object_name(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Record `date` for the 1-based `line`, growing the vector when needed.
fn assign_date(dates: &mut Vec<Option<NaiveDate>>, line: usize, date: Option<NaiveDate>) {
    if line == 0 {
        return;
    }

    if dates.len() < line {
        dates.resize(line, None);
    }

    if let Some(slot) = dates.get_mut(line.saturating_sub(1)) {
        *slot = date;
    }
}

/// Every note under `directories` with uncommitted changes.
///
/// The names are git names, relative to the repository root with `/` on every
/// platform, as [`relative_name`] produces them. Both tracked changes (staged
/// or not, against `HEAD`) and untracked files are included: either makes a
/// blame age describe the file as it was, not the file the user is editing.
///
/// # Errors
///
/// Fails when `git` cannot be run, `HEAD` does not exist, or either status
/// command fails.
pub fn dirty_names(root: &Path, directories: &[&str]) -> Result<HashSet<String>> {
    let mut names = HashSet::new();

    let mut changed = Command::new("git");
    changed
        .arg("--no-pager")
        .args(["diff", "--name-only", "-z", "HEAD", "--"])
        .current_dir(root);
    for directory in directories {
        changed.arg(directory);
    }
    let output = changed.output().context("could not run git")?;
    if !output.status.success() {
        bail!("git diff failed: {}", stderr(&output));
    }
    collect_nul_names(&output.stdout, &mut names);

    let mut untracked = Command::new("git");
    untracked
        .arg("--no-pager")
        .args(["ls-files", "--others", "--exclude-standard", "-z", "--"])
        .current_dir(root);
    for directory in directories {
        untracked.arg(directory);
    }
    let output = untracked.output().context("could not run git")?;
    if !output.status.success() {
        bail!("git ls-files failed: {}", stderr(&output));
    }
    collect_nul_names(&output.stdout, &mut names);

    Ok(names)
}

/// Read NUL-separated git names into `names`.
fn collect_nul_names(bytes: &[u8], names: &mut HashSet<String>) {
    for field in bytes.split(|byte| *byte == 0) {
        if field.is_empty() {
            continue;
        }

        // A non-UTF-8 path can never match a `relative_name` key, so skip it
        // rather than failing the whole batch and disabling blame everywhere.
        if let Ok(name) = std::str::from_utf8(field) {
            names.insert(name.to_owned());
        }
    }
}

/// The newest commit touching each path strictly before `date`.
///
/// One history walk answers this for every path at once, which is the whole
/// point: `git rev-list -1 --before=` walks the graph from `HEAD` down to the
/// date for *each* path it is asked about, so a report over N dossiers paid
/// that walk N times. `git log --name-only` with the same date limit walks
/// once and reports the paths each commit touched, and the first commit seen
/// for a path is the newest one, because `git log` lists commits newest first.
///
/// A path with no answer is absent from the map, not mapped to `None`; callers
/// treat absence as "did not exist yet".
///
/// The paths are git names, as [`relative_name`] produces them: `/` for every
/// separator on every platform. The keys of the map are those same names.
///
/// # Errors
///
/// Fails when `git` cannot be run, the history cannot be read, or a path git
/// reports is not UTF-8.
pub fn last_commits<'p, I>(
    root: &Path,
    date: NaiveDate,
    paths: I,
) -> Result<HashMap<String, String>>
where
    I: IntoIterator<Item = &'p str>,
{
    let output = Command::new("git")
        .arg("--no-pager")
        .args(["-c", "core.quotepath=false"])
        .args(["log", "-z", "--format=%H", "--name-only"])
        .arg(year_first_instant(date))
        .arg("HEAD")
        .arg("--")
        .args(paths)
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git log failed: {}", stderr(&output));
    }

    parse_walk(&output.stdout)
}

/// The `--before` bound for a day: the first instant of `date`.
///
/// `git rev-list --before` compares the committer timestamp against this, so a
/// commit made at any time on the day before `date` is included and one made on
/// `date` itself is not.
fn year_first_instant(date: NaiveDate) -> String {
    format!("--before={date}T00:00:00")
}

/// Read `git log -z --format=%H --name-only` output into path to newest commit.
///
/// `-z` makes every field NUL-terminated, so a path holding any byte but NUL
/// needs no escaping and a path is never confused with a neighbouring field.
/// The only two shapes a non-empty field has are a 40-character commit hash and
/// a path. A path can itself be 40 hex characters, so a hash is only read as a
/// hash when it does not directly follow another hash; in `hash, path, path,
/// hash, path` the second hash that follows a path is unambiguous.
fn parse_walk(bytes: &[u8]) -> Result<HashMap<String, String>> {
    let mut newest = HashMap::new();
    let mut commit: Option<&[u8]> = None;
    let mut previous_was_hash = false;

    for field in bytes.split(|byte| *byte == 0) {
        let field = field.strip_prefix(b"\n").unwrap_or(field);

        if field.is_empty() {
            continue;
        }

        let is_hash =
            field.len() == 40 && field.iter().all(u8::is_ascii_hexdigit) && !previous_was_hash;

        if is_hash {
            commit = Some(field);
            previous_was_hash = true;
            continue;
        }

        previous_was_hash = false;

        let Some(hash) = commit else {
            bail!("git log named a path before any commit");
        };

        let path = std::str::from_utf8(field)
            .context("git returned a path that is not UTF-8")?
            .to_owned();

        // The first commit a path appears under is the newest one that touched
        // it, so a later appearance is older and is left alone.
        if let std::collections::hash_map::Entry::Vacant(slot) = newest.entry(path) {
            let hash = std::str::from_utf8(hash)
                .context("git returned a commit that is not UTF-8")?
                .to_owned();
            slot.insert(hash);
        }
    }

    Ok(newest)
}

/// The hash of the empty tree, in whatever object format the repository uses.
///
/// A dossier created inside the period has no commit before `--from` to diff
/// against, so the empty tree is its base.
///
/// # Errors
///
/// Fails when `git` cannot be run.
pub fn empty_tree(root: &Path) -> Result<String> {
    let output = Command::new("git")
        .arg("mktree")
        .stdin(Stdio::null())
        .current_dir(root)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git mktree failed: {}", stderr(&output));
    }

    let hash = String::from_utf8_lossy(&output.stdout);
    Ok(hash.trim().to_owned())
}

/// A `git diff` command with the settings pinned, ready for the caller's own
/// flags and revisions.
///
/// Every diff bureau prints goes through this, so a user's `diff.external`, a
/// `textconv`, or a `color.diff.*` setting cannot change the bytes.
fn pinned_diff(root: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("--no-pager").current_dir(root);

    for setting in PINNED {
        command.args(["-c", setting]);
    }

    command
        .args(["diff", "--no-ext-diff", "--no-textconv", "--no-color-moved"])
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_DIFF_OPTS");

    clear_injected_config(&mut command);
    command
}

/// The diffs of many paths between the same two trees, in one `git diff`.
///
/// A `base` of `None` is the empty tree, which is what a dossier created inside
/// the period is diffed against; `git diff` spells that as the empty tree's own
/// hash, so the caller never has to know it.
///
/// Every path in `paths` is answered by a single invocation, and the bytes are
/// split back apart by [`FILE_MARKER`]. The paths are git names, as
/// [`relative_name`] produces them, and they are used as the pathspec; a path
/// with no changes is simply absent from the map.
///
/// `--follow` is deliberately not passed. It only ever affected a path that the
/// base tree does not hold under the same name, and the report's base for a
/// dossier always comes from a walk that name-limited to that dossier's own
/// current path -- so the walk never follows the rename either, and the base it
/// finds is a commit where the path already exists. A one-path `git diff` over
/// a path present in both trees never performs rename detection, so `--follow`
/// could not change a byte here. Removing it also removes the `git --version`
/// call and the version warning that used to guard it.
///
/// # Errors
///
/// Fails when `git` cannot be run or the diff cannot be produced.
pub fn diffs<'p, I>(
    root: &Path,
    base: Option<&str>,
    head: &str,
    paths: I,
    color: bool,
) -> Result<HashMap<String, String>>
where
    I: IntoIterator<Item = &'p str>,
{
    let paths: Vec<&str> = paths.into_iter().collect();

    let mut command = pinned_diff(root);
    command
        .arg(if color {
            "--color=always"
        } else {
            "--no-color"
        })
        .args(["--line-prefix", FILE_MARKER]);

    let output = command
        .arg(base.unwrap_or(EMPTY_TREE))
        .arg(head)
        .arg("--")
        .args(&paths)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git diff failed: {}", stderr(&output));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut diffs = parse_diff(&text);

    // Every path asked about gets an answer, so a caller can tell "no changes"
    // from "not asked" without consulting the input again.
    for path in paths {
        diffs.entry(path.to_owned()).or_default();
    }

    Ok(diffs)
}

/// One path's uncommitted changes against `HEAD`.
///
/// This is the full diff `bureau worklog` shows before it asks for the message;
/// an untracked path has no such diff, which is why the caller asks
/// [`has_changes`] first.
///
/// # Errors
///
/// Fails when `git` cannot be run or the diff cannot be produced.
pub fn diff_worktree(root: &Path, path: &Path, color: bool) -> Result<String> {
    let mut command = pinned_diff(root);
    command.arg(if color {
        "--color=always"
    } else {
        "--no-color"
    });

    let output = command
        .arg("HEAD")
        .arg("--")
        .arg(path)
        .output()
        .context("could not run git")?;

    if !output.status.success() {
        bail!("git diff failed: {}", stderr(&output));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The compact summary of the changes between `base` and `HEAD`.
///
/// Used for the receipt `bureau worklog` prints after the commits it made. The
/// pathspec keeps the summary to the files the command touched, and `base` is
/// the commit the run started from (or the empty tree, for a repository whose
/// first commit was made by the run).
///
/// # Errors
///
/// Fails when `git` cannot be run or the summary cannot be produced.
pub fn summary<'p, I>(root: &Path, base: &str, paths: I, color: bool) -> Result<String>
where
    I: IntoIterator<Item = &'p Path>,
{
    let mut command = pinned_diff(root);
    command
        .arg(if color {
            "--color=always"
        } else {
            "--no-color"
        })
        .arg("--compact-summary")
        .arg(base)
        .arg("HEAD")
        .arg("--")
        .args(paths);

    let output = command.output().context("could not run git")?;

    if !output.status.success() {
        bail!("git diff failed: {}", stderr(&output));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The marker that starts each file's diff in the batched output.
///
/// `--line-prefix` puts it at the front of *every* line, which is what makes
/// the split exact: a `diff --git` line inside a file's own content is prefixed
/// too, so it cannot be mistaken for the start of the next file. The marker is
/// removed again before the bytes are handed back, and it is one byte for the
/// same reason. Colour codes are emitted after the prefix, so a coloured diff
/// is split -- and reassembled -- exactly like a plain one.
const FILE_MARKER: &str = "\u{1}";

/// The sequence git ends every coloured line with.
const RESET: &str = "\u{1b}[m";

/// The empty tree's object id in a SHA-1 repository, which is every repository
/// bureau is likely to meet. A SHA-256 repository has a different one, which is
/// why [`empty_tree`] asks the repository rather than assuming this.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Split batched `git diff` output back into one diff per file.
///
/// A path git produced no diff for gets an empty string rather than being
/// absent, because the caller's question is "what is this path's diff" and "no
/// changes" is an answer, not a missing one. A path the caller asked about and
/// the walk did not report never reaches here; the caller leaves those out.
fn parse_diff(text: &str) -> HashMap<String, String> {
    let mut diffs: HashMap<String, String> = HashMap::new();
    let mut current: Option<String> = None;
    let mut body = String::new();

    for line in text.split_inclusive('\n') {
        let Some(rest) = line.strip_prefix(FILE_MARKER) else {
            continue;
        };

        // A coloured line opens with the SGR sequence git paints this kind of
        // line with, so which kind it is has to be read past that. The line
        // itself is kept whole: git's own codes, the reset that ends each
        // coloured line included, are the bytes a one-path diff would carry.
        if let Some(pair) = unpaint(rest).strip_prefix("diff --git ") {
            if let Some(previous) = current.replace(diff_path(pair)) {
                diffs.insert(previous, std::mem::take(&mut body));
            }

            body.push_str(rest);
            continue;
        }

        if current.is_some() {
            body.push_str(rest);
        }
    }

    if let Some(previous) = current {
        diffs.insert(previous, body);
    }

    diffs
}

/// The text of a line with any leading SGR colour sequence removed.
///
/// A coloured line opens with `ESC [ ... m`; the bytes that follow are the
/// bytes the same line has when it is not coloured.
fn unpaint(line: &str) -> &str {
    let Some(rest) = line.strip_prefix('\u{1b}') else {
        return line;
    };

    let Some(rest) = rest.strip_prefix('[') else {
        return line;
    };

    rest.find('m')
        .map_or(line, |end| rest.get(end.saturating_add(1)..).unwrap_or(""))
}

/// The new path out of a `diff --git a/<old> b/<new>` line.
///
/// The two paths are separated by ` b/`, and the first one cannot contain that
/// sequence, so the last occurrence starts the second path. A path git had to
/// quote for reasons `core.quotepath` does not control is unquoted here.
fn diff_path(pair: &str) -> String {
    // A coloured `diff --git` line resets its colour at the end, which lands
    // between the path and the newline.
    let pair = pair.strip_suffix('\n').unwrap_or(pair);
    let pair = pair.strip_suffix(RESET).unwrap_or(pair);

    let new = pair.rsplit_once(" b/").map_or(pair, |(_, new)| new);

    unquote(new)
}

/// Undo git's C-style quoting of a path, if this one is quoted.
///
/// `core.quotepath=false` is pinned on the diff, so a quoted path here means
/// only that it holds a character git always quotes -- a quote, a backslash or
/// a control character. Octal escapes are read back the way git writes them,
/// and anything unrecognised is left as it came.
fn unquote(path: &str) -> String {
    let Some(inner) = path
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return path.to_owned();
    };

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();

    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }

        let Some(escaped) = chars.next() else {
            out.push('\\');
            break;
        };

        if let Some(octal) = escaped.to_digit(8) {
            // Git writes one byte per escape, so the value is assembled from up
            // to three octal digits and pushed as the UTF-8 encoding of that
            // byte, which is what the original file name held.
            let mut value = octal;
            let mut digits: u32 = 1;

            while digits < 3 {
                let Some(next) = chars.clone().next().and_then(|c| c.to_digit(8)) else {
                    break;
                };
                chars.next();
                let Some(scaled) = value.checked_mul(8) else {
                    break;
                };
                let Some(sum) = scaled.checked_add(next) else {
                    break;
                };
                value = sum;
                digits = digits.saturating_add(1);
            }

            out.push(char::from(u8::try_from(value).unwrap_or(b'?')));
            continue;
        }

        match escaped {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            other => out.push(other),
        }
    }

    out
}

/// Drop the environment's own `-c` injections, so the pinned settings are the
/// only ones in play.
fn clear_injected_config(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
        let Some(key) = key.to_str() else {
            continue;
        };

        if key == "GIT_CONFIG_COUNT"
            || key.starts_with("GIT_CONFIG_KEY_")
            || key.starts_with("GIT_CONFIG_VALUE_")
        {
            command.env_remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::commands::tests::Scratch;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    /// Run git in `root`, failing the test when it does.
    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "bureau")
            .env("GIT_AUTHOR_EMAIL", "bureau@example.invalid")
            .env("GIT_COMMITTER_NAME", "bureau")
            .env("GIT_COMMITTER_EMAIL", "bureau@example.invalid")
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Run git with both dates pinned, so a line's age is not the test's age.
    fn git_at(root: &Path, args: &[&str], when: &str) {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "bureau")
            .env("GIT_AUTHOR_EMAIL", "bureau@example.invalid")
            .env("GIT_COMMITTER_NAME", "bureau")
            .env("GIT_COMMITTER_EMAIL", "bureau@example.invalid")
            .env("GIT_AUTHOR_DATE", when)
            .env("GIT_COMMITTER_DATE", when)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A repository with one committed file and a second commit changing it.
    fn repository(name: &str) -> Scratch {
        let scratch = Scratch::new(name).unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        scratch.write("f.md", "one\ntwo\n").unwrap();
        git(root, &["add", "f.md"]);
        git(root, &["commit", "-qm", "one"]);
        scratch.write("f.md", "one\nTWO\n").unwrap();
        git(root, &["commit", "-qam", "two"]);
        scratch
    }

    /// The one path's diff, or empty text when the batch had none for it.
    fn diff_of(root: &Path, base: Option<&str>, head: &str, path: &str, color: bool) -> String {
        diffs(root, base, head, [path], color)
            .unwrap()
            .remove(path)
            .unwrap_or_default()
    }

    /// What `git rev-list -1 --before=... HEAD -- <path>` says, one path at a
    /// time, which is what the batched walk has to agree with.
    fn rev_list(root: &Path, date: NaiveDate, path: &str) -> Option<String> {
        let output = Command::new("git")
            .args([
                "rev-list",
                "-1",
                &format!("--before={date}T00:00:00"),
                "HEAD",
                "--",
                path,
            ])
            .current_dir(root)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "git rev-list failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let hash = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (!hash.is_empty()).then_some(hash)
    }

    #[test]
    fn a_commit_title_names_the_file_without_its_directory_or_extension() {
        assert_eq!(
            commit_title("new dossier", Path::new("dossiers/1234 - fewafw.md")),
            "new dossier: 1234 - fewafw"
        );
        assert_eq!(
            commit_title("new entry", Path::new("entries/2026-10-17.md")),
            "new entry: 2026-10-17"
        );
        assert_eq!(
            commit_title("update entry", Path::new("entries/2026-10-17.md")),
            "update entry: 2026-10-17"
        );
        assert_eq!(
            commit_title("worklog", Path::new("dossiers/v10.1.23 - docs.md")),
            "worklog: v10.1.23 - docs"
        );
    }

    #[test]
    fn history_helpers_read_the_repository() {
        let scratch = repository("git-history");
        let root = scratch.path();

        assert!(has_head(root).unwrap());
        assert!(head(root).unwrap().is_some());
        assert_eq!(
            empty_tree(root).unwrap(),
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
        );

        let unborn = Scratch::new("git-unborn").unwrap();
        git(unborn.path(), &["init", "-q"]);
        assert!(!has_head(unborn.path()).unwrap());
        assert!(head(unborn.path()).unwrap().is_none());
    }

    #[test]
    fn blame_dates_follow_the_last_author_date_of_each_line() {
        let scratch = Scratch::new("git-blame-dates").unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        scratch.write("f.md", "one\ntwo\n").unwrap();
        git(root, &["add", "f.md"]);
        git_at(root, &["commit", "-qm", "one"], "2026-09-01T12:00:00");
        scratch.write("f.md", "one\nTWO\nthree\n").unwrap();
        git_at(root, &["commit", "-qam", "two"], "2026-10-01T12:00:00");
        // A whitespace-only edit must not refresh the first line.
        scratch.write("f.md", " one\nTWO\nthree\n").unwrap();
        git_at(root, &["commit", "-qam", "indent"], "2026-11-01T12:00:00");

        let dates = blame_dates(root, Path::new("f.md")).unwrap();

        assert_eq!(dates.len(), 3);
        assert_eq!(
            dates.first().copied().flatten(),
            Some(date(2026, 9, 1)),
            "{dates:?}"
        );
        assert_eq!(
            dates.get(1).copied().flatten(),
            Some(date(2026, 10, 1)),
            "{dates:?}"
        );
        assert_eq!(
            dates.get(2).copied().flatten(),
            Some(date(2026, 10, 1)),
            "{dates:?}"
        );
    }

    #[test]
    fn blame_dates_keep_a_repeated_commit_apart() {
        let scratch = Scratch::new("git-blame-interleaved").unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        scratch.write("f.md", "one\ntwo\nthree\n").unwrap();
        git(root, &["add", "f.md"]);
        git_at(root, &["commit", "-qm", "one"], "2026-09-01T12:00:00");
        scratch.write("f.md", "one\nTWO\nthree\n").unwrap();
        git_at(root, &["commit", "-qam", "two"], "2026-10-01T12:00:00");

        let dates = blame_dates(root, Path::new("f.md")).unwrap();

        // The first and third lines are from the first commit; the middle one
        // is from the second. A parser that only remembers the previous commit
        // would date the third line with the second commit.
        assert_eq!(dates.len(), 3);
        assert_eq!(
            dates.first().copied().flatten(),
            Some(date(2026, 9, 1)),
            "{dates:?}"
        );
        assert_eq!(
            dates.get(1).copied().flatten(),
            Some(date(2026, 10, 1)),
            "{dates:?}"
        );
        assert_eq!(
            dates.get(2).copied().flatten(),
            Some(date(2026, 9, 1)),
            "{dates:?}"
        );
    }

    #[test]
    fn numeric_commit_metadata_is_not_read_as_a_line_header() {
        let scratch = Scratch::new("git-blame-numeric-summary").unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        scratch.write("f.md", "one\ntwo\n").unwrap();
        git(root, &["add", "f.md"]);
        git_at(root, &["commit", "-qm", "2026 12"], "2026-09-01T12:00:00");

        let dates = blame_dates(root, Path::new("f.md")).unwrap();

        assert_eq!(dates.len(), 2);
        assert_eq!(dates.first().copied().flatten(), Some(date(2026, 9, 1)));
        assert_eq!(dates.get(1).copied().flatten(), Some(date(2026, 9, 1)));
    }

    #[test]
    fn a_non_utf8_dirty_path_is_skipped_rather_than_failing_the_batch() {
        let mut names = HashSet::new();

        collect_nul_names(b"dossiers/a.md\0dossiers/\xff.md\0", &mut names);

        assert!(names.contains("dossiers/a.md"), "{names:?}");
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn dirty_names_lists_tracked_and_untracked_changes() {
        let scratch = Scratch::new("git-dirty-names").unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        scratch.write("dossiers/A.md", "# A\n").unwrap();
        scratch.write("dossiers/B.md", "# B\n").unwrap();
        scratch.write("entries/2026-09-19.md", "# E\n").unwrap();
        git(root, &["add", "-A"]);
        git_at(root, &["commit", "-qm", "base"], "2026-09-01T12:00:00");

        scratch.write("dossiers/A.md", "# A changed\n").unwrap();
        scratch.write("dossiers/C.md", "# C\n").unwrap();
        scratch
            .write("entries/2026-09-19.md", "# E changed\n")
            .unwrap();

        let names = dirty_names(root, &["dossiers"]).unwrap();

        assert!(names.contains("dossiers/A.md"), "{names:?}");
        assert!(names.contains("dossiers/C.md"), "{names:?}");
        assert!(!names.contains("dossiers/B.md"), "{names:?}");
        assert!(
            !names.contains("entries/2026-09-19.md"),
            "the pathspec should limit the answer: {names:?}"
        );
    }

    #[test]
    fn tracked_markdown_makes_a_notes_repository() {
        let scratch = Scratch::new("git-tracked-notes").unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);

        assert!(!has_tracked_markdown(root, &["dossiers", "entries"]).unwrap());

        scratch.write("dossiers/A.md", "# A\n").unwrap();
        assert!(!has_tracked_markdown(root, &["dossiers", "entries"]).unwrap());

        scratch.write("dossiers/.gitkeep", "").unwrap();
        git(root, &["add", "dossiers/.gitkeep"]);
        assert!(!has_tracked_markdown(root, &["dossiers", "entries"]).unwrap());

        git(root, &["add", "dossiers/A.md"]);
        assert!(has_tracked_markdown(root, &["dossiers", "entries"]).unwrap());

        let entries = Scratch::new("git-tracked-entries").unwrap();
        let entries_root = entries.path();
        git(entries_root, &["init", "-q"]);
        entries
            .write("entries/2026-09-20.md", "# 2026-09-20\n")
            .unwrap();
        git(entries_root, &["add", "entries/2026-09-20.md"]);
        assert!(has_tracked_markdown(entries_root, &["dossiers", "entries"]).unwrap());

        // A note deeper than the report reads does not count either.
        let nested = Scratch::new("git-tracked-nested").unwrap();
        let nested_root = nested.path();
        git(nested_root, &["init", "-q"]);
        nested.write("dossiers/sub/A.md", "# A\n").unwrap();
        git(nested_root, &["add", "dossiers/sub/A.md"]);
        assert!(!has_tracked_markdown(nested_root, &["dossiers", "entries"]).unwrap());

        let other = Scratch::new("git-tracked-other").unwrap();
        let other_root = other.path();
        git(other_root, &["init", "-q"]);
        other.write("README.md", "# notes\n").unwrap();
        git(other_root, &["add", "README.md"]);
        assert!(!has_tracked_markdown(other_root, &["dossiers", "entries"]).unwrap());
    }

    #[test]
    fn discovery_asks_git_about_the_repository() {
        let empty = Scratch::new("git-discover-empty").unwrap();
        assert_eq!(discover(empty.path()).unwrap(), None);

        let scratch = repository("git-discover");
        let root = scratch.path().canonicalize().unwrap();

        // `git rev-parse` prints the path git's way, with `/` separators, while
        // `canonicalize` on Windows answers with a `\\?\` verbatim path. Both
        // name the same directory, so the two are compared in one spelling.
        let canonical = |path: &Path| path.canonicalize().unwrap();
        assert_eq!(
            discover(root.as_path())
                .unwrap()
                .map(|path| canonical(&path)),
            Some(root.clone())
        );

        let subdirectory = root.join("sub");
        fs::create_dir_all(&subdirectory).unwrap();
        assert_eq!(
            discover(subdirectory.as_path())
                .unwrap()
                .map(|path| canonical(&path)),
            Some(root.clone())
        );

        let worktree = root.join("linked");
        git(
            root.as_path(),
            &["worktree", "add", "-q", "linked", "-b", "linked-branch"],
        );
        assert_eq!(
            discover(worktree.as_path())
                .unwrap()
                .map(|path| canonical(&path)),
            Some(worktree.canonicalize().unwrap())
        );

        let dot_git = root.join(".git");
        assert!(discover(dot_git.as_path()).is_err());

        let bare = Scratch::new("git-discover-bare").unwrap();
        bare.git(&["init", "--bare", "-q"]);
        assert!(discover(bare.path()).is_err());
    }

    #[test]
    fn local_config_is_read_and_written() {
        let scratch = Scratch::new("git-config").unwrap();
        scratch.init_git();

        assert_eq!(
            config_get(scratch.path(), "user.name").unwrap().as_deref(),
            Some("bureau")
        );
        assert_eq!(config_get(scratch.path(), "bureau.not-set").unwrap(), None);

        config_set(scratch.path(), "core.quotepath", "false").unwrap();
        assert_eq!(
            config_get(scratch.path(), "core.quotepath")
                .unwrap()
                .as_deref(),
            Some("false")
        );
    }

    #[test]
    fn a_forced_commit_stages_an_ignored_file() {
        let scratch = Scratch::new("git-commit-force").unwrap();
        scratch.init_git();
        scratch.write(".gitignore", ".nvim.lua\n").unwrap();
        scratch.write(".nvim.lua", "-- local\n").unwrap();

        commit_force(
            scratch.path(),
            &[Path::new(".nvim.lua")],
            "init: set up bureau",
        )
        .unwrap();

        assert!(scratch.git_output(&["ls-files"]).contains(".nvim.lua"));
    }

    #[test]
    fn the_version_is_read_from_git() {
        let scratch = Scratch::new("git-version").unwrap();
        let (major, _minor) = version(scratch.path()).unwrap();
        assert!(major >= 2, "unexpected git major version: {major}");
    }

    #[test]
    fn worktree_changes_are_detected_and_summarized() {
        let scratch = repository("git-worktree");
        let root = scratch.path();
        let path = Path::new("f.md");

        assert!(!has_changes(root, path).unwrap());
        assert!(!is_dirty(root, path).unwrap());

        scratch.write("f.md", "one\nTWO\nTHREE\n").unwrap();

        assert!(has_changes(root, path).unwrap());
        assert!(is_dirty(root, path).unwrap());
        let diff = diff_worktree(root, path, false).unwrap();
        assert!(diff.contains("+THREE"), "{diff}");

        // An untracked file is dirty, but has no diff against HEAD.
        let untracked = Path::new("new.md");
        scratch.write("new.md", "new\n").unwrap();
        assert!(is_dirty(root, untracked).unwrap());
        assert!(!has_changes(root, untracked).unwrap());

        let summary = summary(root, "HEAD~1", [path], false).unwrap();
        assert!(summary.contains("f.md"), "{summary}");
        assert!(summary.contains("1 file changed"), "{summary}");
    }

    #[test]
    fn one_walk_answers_every_path() {
        let scratch = repository("git-walk");
        let root = scratch.path();
        scratch.write("other.md", "one\n").unwrap();
        git(root, &["add", "other.md"]);
        git(root, &["commit", "-qm", "other"]);
        scratch.write("other.md", "one\nTWO\n").unwrap();
        git(root, &["commit", "-qam", "other again"]);
        // A path with a space and a path with a non-ASCII character, because
        // both have to survive the walk's encoding.
        scratch.write("with space.md", "x\n").unwrap();
        scratch.write("kött.md", "y\n").unwrap();
        git(root, &["add", "--", "with space.md", "kött.md"]);
        git(root, &["commit", "-qm", "two more"]);

        let paths = ["f.md", "other.md", "with space.md", "kött.md", "never.md"];

        let walked = last_commits(root, date(2030, 1, 1), paths).unwrap();

        for path in paths {
            assert_eq!(
                walked.get(path).map(String::as_str),
                rev_list(root, date(2030, 1, 1), path).as_deref(),
                "{path}"
            );
        }

        // A date before the repository existed has no answer for anything.
        let none = last_commits(root, date(2000, 1, 1), paths).unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_batched_diff_is_the_bytes_of_one_alone() {
        let scratch = repository("git-batched");
        let root = scratch.path();
        scratch.write("second.md", "alpha\n").unwrap();
        git(root, &["add", "second.md"]);
        git(root, &["commit", "-qm", "second"]);
        scratch.write("f.md", "one\nTWO\nTHREE\n").unwrap();
        scratch.write("second.md", "alpha\nBETA\n").unwrap();
        git(root, &["commit", "-qam", "both again"]);

        let paths = ["f.md", "second.md", "absent.md"];
        let batched = diffs(root, Some("HEAD~1"), "HEAD", paths, false).unwrap();

        for path in paths {
            // `git diff` on this path alone, with the same pinned settings.
            let alone = Command::new("git")
                .args(["-c", "diff.algorithm=histogram"])
                .args(["diff", "--no-color", "HEAD~1", "HEAD", "--", path])
                .current_dir(root)
                .output()
                .unwrap();

            assert_eq!(
                batched.get(path).map(String::as_str),
                Some(String::from_utf8_lossy(&alone.stdout).into_owned().as_str()),
                "{path}"
            );
        }
    }

    #[test]
    fn a_rename_is_not_followed_into_a_diff() {
        // The report's base for a path comes from a walk that is limited to
        // that path and does not follow renames, so the base always holds the
        // path under its current name -- and a one-path diff over a path in
        // both trees never runs rename detection. The batched diff therefore
        // matches git with and without `--follow` here.
        let scratch = repository("git-rename");
        let root = scratch.path();
        git(root, &["mv", "f.md", "g.md"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "renamed"]);
        // A commit after the rename, so the base is the rename itself and the
        // path exists under its current name on both sides of the diff.
        scratch.write("g.md", "one\nTWO\nTHREE\n").unwrap();
        git(root, &["commit", "-qam", "changed after the rename"]);

        // The rename commit, which holds `g.md`, against the commit after it:
        // the same shape the report diffs, with the path on both sides.
        let rename = rev_list(root, date(2030, 1, 1), "g.md").unwrap();
        let base = {
            let out = Command::new("git")
                .args(["rev-parse", &format!("{rename}~1")])
                .current_dir(root)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        assert_ne!(base, rename, "the fixture did not rename anything");

        let batched = diff_of(root, Some(&base), "HEAD", "g.md", false);

        let followed = Command::new("git")
            .args(["-c", "diff.algorithm=histogram"])
            .args([
                "diff",
                "--no-color",
                "--follow",
                &base,
                "HEAD",
                "--",
                "g.md",
            ])
            .current_dir(root)
            .output()
            .unwrap();

        assert_eq!(
            batched,
            String::from_utf8_lossy(&followed.stdout).into_owned(),
            "base={base} batched={batched:?} followed={:?}",
            String::from_utf8_lossy(&followed.stdout)
        );
        assert!(
            batched.contains("+THREE"),
            "base={base} batched={batched:?} followed={:?}",
            String::from_utf8_lossy(&followed.stdout)
        );
    }

    #[test]
    fn a_hostile_configuration_cannot_change_the_diff() {
        let scratch = repository("git-pinned");
        let root = scratch.path();
        git(root, &["config", "diff.algorithm", "myers"]);
        git(root, &["config", "diff.noprefix", "true"]);
        git(root, &["config", "color.diff.meta", "yellow"]);
        git(root, &["config", "color.diff.frag", "magenta"]);
        git(
            root,
            &["config", "diff.external", "sh -c 'echo EXTERNAL_RAN'"],
        );
        git(
            root,
            &["config", "diff.bin.textconv", "sh -c 'echo TEXTCONV_RAN'"],
        );
        scratch.write(".gitattributes", "*.md diff=bin\n").unwrap();

        // Control: unpinned, git really does run the configured tool.
        let raw = Command::new("git")
            .args(["diff", "HEAD~1", "HEAD", "--", "f.md"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&raw.stdout).contains("EXTERNAL_RAN"),
            "the control did not run the external diff"
        );

        let diff = diff_of(root, Some("HEAD~1"), "HEAD", "f.md", false);

        assert!(diff.contains("-two"), "{diff}");
        assert!(diff.contains("+TWO"), "{diff}");
        assert!(!diff.contains('\x1b'), "{diff:?}");
        assert!(!diff.contains("EXTERNAL_RAN"), "{diff}");
        assert!(!diff.contains("TEXTCONV_RAN"), "{diff}");
    }

    #[test]
    fn a_coloured_diff_uses_only_the_pinned_slots() {
        let scratch = repository("git-colour");
        let root = scratch.path();
        git(root, &["config", "color.diff.meta", "yellow"]);
        git(root, &["config", "color.diff.frag", "magenta"]);
        git(root, &["config", "color.moved", "true"]);

        // Control: unpinned, the hostile slots leak into the output.
        let raw = Command::new("git")
            .args([
                "-c",
                "color.ui=always",
                "diff",
                "HEAD~1",
                "HEAD",
                "--",
                "f.md",
            ])
            .current_dir(root)
            .output()
            .unwrap();
        let raw = String::from_utf8_lossy(&raw.stdout).into_owned();
        assert!(raw.contains("33m"), "the control lost its yellow: {raw:?}");

        let diff = diff_of(root, Some("HEAD~1"), "HEAD", "f.md", true);

        assert!(diff.contains("31m"), "no red: {diff:?}");
        assert!(diff.contains("32m"), "no green: {diff:?}");
        for leaked in ["33m", "34m", "35m", "36m"] {
            assert!(!diff.contains(leaked), "{leaked} leaked: {diff:?}");
        }
    }

    #[test]
    fn a_missing_path_is_not_a_source_of_bytes() {
        let scratch = repository("git-missing");
        let root = scratch.path();
        fs::write(root.join("other.md"), "x\n").unwrap();

        let diffs = diffs(root, Some("HEAD~1"), "HEAD", ["other.md"], false).unwrap();

        assert_eq!(
            diffs.get("other.md").map(String::as_str),
            Some(""),
            "{diffs:?}"
        );
    }
}
