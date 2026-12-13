# Stale task ages

Issue: [#19](https://github.com/ErikKarlgren/bureau/issues/19)
Branch: `feat/19-stale-tasks`
Status: design settled, implementation not started.

## Settled decisions

- [x] A task's age comes from `git blame --porcelain -w`, using author time.
- [x] A task's age is the newest bullet in its subtree: its own line plus every descendant bullet, task or non-task.
- [x] A task is stale when it is open and its age is at least 30 days.
- [x] `[stale: 73d]` is printed after two spaces at the end of the task line, only on stale open tasks.
- [x] The marker is bold yellow in the tree; it is plain in quickfix and in pipes. Neovim's quickfix does not interpret ANSI in a message.
- [x] Blame only dossiers with at least one open task. Skip sealed, dirty, untracked and finished-only dossiers.
- [x] `--filter` and `--menu` blame only the selected dossier.
- [x] Entries never use blame: every task in an entry has the entry's date as its age.
- [x] `--stale` conflicts with `--all`.
- [x] `--stale` widens `BLOCKED` itself: it lists the work a wait is holding up. It never prints `FINISHED`.
- [x] Default tree order stays as it is; stale markers appear wherever a stale task already prints.
- [x] `--stale` tree order: entries first (oldest date first), then dossiers by their oldest stale task; ties by stale count descending, then name.
- [x] `--stale --quickfix` lists every stale location, oldest first, ignoring `ACTIONABLE`/`BLOCKED`; ties by path, then line.
- [x] The generated `.nvim.lua` accepts `--stale` for `tasks` and `tasks-telescope`, rejects it together with `--all`, and passes it through with `--quickfix`.
- [x] No cache now. Keep blame behind one injected provider so a cache can wrap it later.
- [x] Held-up task counts in non-stale views are a separate commit after this plan; they are not designed here.

## Open decisions

- [ ] Empty tree under `--stale`: print `No stale tasks`, or keep the existing `No actionable tasks`?
- [ ] Blame failure for one note: warn on stderr and omit that note's ages, or skip silently? Prefer the warning, matching how unreadable notes are handled.
- [ ] Confirm the `--stale` tree tiebreak above: stale count descending, then name ascending.
- [ ] Confirm the marker order when a wait is both stale and holds up work: `[stale: 73d]` then `[held up: N]` (the held-up count lands in a later commit).

## 0. Branch and plan

- [x] Create `.worktrees/feat-19-stale-tasks` on `feat/19-stale-tasks`.
- [x] Write this plan with granular checkboxes.
- [ ] Commit the plan.

## 1. CLI and plumbing

- [ ] Add `stale: bool` to `TasksArgs`, with `conflicts_with = "all"` and help text.
- [ ] Add the stale view to the task scope model: sections `ACTIONABLE` and widened `BLOCKED`, no `FINISHED`, stale matches only.
- [ ] Thread `today: NaiveDate` into `run_in`; `run` supplies `Local::now().date_naive()`.
- [ ] Add a blame provider parameter to `run_in`, in the style of `report`'s differ, so command tests can supply fixed line dates without git.
- [ ] CLI tests: `--stale` alone is accepted; `--stale --all` is rejected; `--stale` with `--filter`, `--menu` and `--quickfix` is accepted.
- [ ] `cargo fmt --check`, `cargo check --locked`.
- [ ] Commit.

## 2. Git blame IO

- [ ] Add `git::blame_times(root, path)`, running `git blame --porcelain -w -- <path>`.
- [ ] Parse `--porcelain` groups: the header's final-line range, `author-time`, and the current line numbers.
- [ ] Return the current file's line -> date mapping; document line numbering and CRLF handling.
- [ ] Convert `author-time` to the machine's local date, matching the calendar the rest of the tool uses.
- [ ] Handle no `HEAD`, an untracked path, and a path absent from `HEAD`: no ages for that note, warning on stderr, the rest of the run continues.
- [ ] Batch the dirty/tracked checks instead of one `git status` or `git ls-files` per dossier.
- [ ] Unit-test the parser against a real `git blame` output fixture, including grouped lines and author times.
- [ ] Command-level test with a scratch git repo: commits at fixed dates, old and new tasks, exact day ages.
- [ ] Reuse or extract the git test helpers currently in `commands/report.rs` tests.
- [ ] Commit.

## 3. Pure age model

- [ ] In `src/tasks.rs`, compute per-node dates bottom-up from the line map, including non-task bullets.
- [ ] Compute whole-day ages from an injected `today`; clamp future dates and clock skew to zero.
- [ ] Add the stale predicate: open task and age at least `STALE_DAYS` (30).
- [ ] Keep finished tasks out of markers and stale selection.
- [ ] Tests: own line only; child task newer than parent; non-task child newer than parent; freshest descendant wins; stale child under a fresh parent; finished-only subtree; 29d/30d boundary; future date; empty task text.
- [ ] Commit.

## 4. Tree rendering

- [ ] Pass ages and the stale filter into the renderer without making the parser read git.
- [ ] Append `  [stale: Nd]` to stale open task lines only; preserve task markers, indentation and non-task ancestors.
- [ ] `--stale` view: widen `BLOCKED` to blocked tasks, never print `FINISHED`, print only stale matches plus their context.
- [ ] Add a `Palette` style for the age marker: bold yellow on a terminal, plain when colour is off.
- [ ] Decide and implement the stale empty state (`No stale tasks` if agreed).
- [ ] Tests: exact tree output with markers; stale view includes stale children under a fresh wait; fresh ancestors print as context with no marker; default output unchanged apart from markers; colour on/off equality.
- [ ] Commit.

## 5. Ordering

- [ ] Compute each dossier's oldest stale age and stale count once per run.
- [ ] Stale tree: entries first in existing date order, then dossiers by oldest stale age, stale count, name.
- [ ] Use the same dossier order in both sections.
- [ ] Default tree order stays mtime/recency based.
- [ ] Tests: order, tiebreaks, a dossier with no stale task is absent, entries first, filtered run has one dossier.
- [ ] Commit.

## 6. Quickfix

- [ ] Default `--quickfix`: append the marker to stale tasks, keep the existing section/source order.
- [ ] `--stale --quickfix`: collect every stale location, including work under waits, sort by age descending, then path and line; no section grouping.
- [ ] Keep `path:line:column:` cyan and the task text plain; the marker is part of the text.
- [ ] Tests: default markers and order; stale global order ignores sections; work under a wait is included; entries interleave by date; filtered/menu runs; empty output; colour.
- [ ] Commit.

## 7. Entries

- [ ] Entry task ages come from the entry's date for every task; no blame and no line map.
- [ ] Per-task markers remain, for consistency with dossiers.
- [ ] Tests: old entry; a task added to an old entry still uses the entry date; entry included in tree and quickfix stale runs; ordering.
- [ ] Commit.

## 8. Blame selection and failures

- [ ] Blame only notes that will print at least one open task.
- [ ] Skip dirty notes, untracked notes and notes with no `HEAD`.
- [ ] With `--filter`/`--menu`, blame only the selected dossier.
- [ ] One blame failure warns and omits ages for that note; it does not fail the run.
- [ ] Tests: dirty skipped; untracked skipped; finished-only note not blamed; filtered run blames one; a provider failure warns.
- [ ] Commit.

## 9. Neovim template

- [ ] Update `templates/nvim.lua`: accept `--stale` for `tasks`/`tasks-telescope`, reject `--stale --all`, pass the flag through.
- [ ] Update completion for task flags if cheap.
- [ ] Update the init tests/fixtures that cover the generated `.nvim.lua`.
- [ ] Note in the docs that existing generated files do not update automatically; the long-term versioning item stays in `TASKS.md`.
- [ ] Commit.

## 10. Documentation

- [ ] `docs/subcommands/tasks.md`: usage table, `--stale`, marker format, age rules, stale view scope, ordering, quickfix, colour, empty state and conflicts.
- [ ] `README.md`: update the `bureau tasks` paragraph.
- [ ] `TASKS.md`: add the cache follow-up and its trigger; keep dossier-level staleness and statistics for later; note that held-up counts are a separate commit.
- [ ] Manual check snippets for tree, `--stale`, `--quickfix`, filtered runs and `NO_COLOR`.
- [ ] Commit.

## 11. Performance and cache readiness

- [ ] Keep `git::blame_times` as the only blame IO; all age calculations stay pure.
- [ ] Measure `time cargo run -- tasks` and `time cargo run -- tasks --quickfix` on this repo and on a larger notes repo; record the numbers.
- [ ] Do not add a cache. Add a `TASKS.md` follow-up: content-hash cache under `.git/bureau/ages`, added when the blame phase exceeds roughly 0.5-1 s on the quickfix path.
- [ ] Confirm the optional commit-graph behaviour from `bureau init` is not required.
- [ ] Commit.

## 12. Verification

- [ ] `just ci`.
- [ ] `just ci-full` if the Lua/spell/workflow checks are available.
- [ ] Default `tasks` output is unchanged apart from stale markers.
- [ ] `tasks --all` still works and still conflicts with `--stale`.
- [ ] `tasks --stale` tree and quickfix outputs match the documented examples.
- [ ] `NO_COLOR=1` and a piped run produce plain text.
- [ ] Manual `:Bureau tasks --stale` check in Neovim.
- [ ] `bureau tasks` still writes nothing.
- [ ] Commit any test/docs corrections.

## 13. Cleanup

- [ ] Delete this plan after the feature is implemented.

## Out of scope for this plan

- [ ] Held-up task counts in the non-stale views. Separate commit in this branch, after the stale work lands; see [held-up counts](19-held-up-counts.md).
- [ ] A cache for blame ages.
- [ ] `bureau dossiers`.
- [ ] Dossier-level staleness warnings.
