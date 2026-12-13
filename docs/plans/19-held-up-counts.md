# Held-up task counts

Branch: `feat/19-stale-tasks`
Related: [stale task ages](19-stale-tasks.md)
Status: design settled, implementation not started.

## Settled decisions

- [x] The annotation is `[held up: N]`, after two spaces at the end of a `[?]` line.
- [x] It counts every unfinished task in the wait's subtree, at any depth.
- [x] It excludes the wait itself and every finished/cancelled task.
- [x] A nested wait and its work are counted; they are held up by the outer wait too.
- [x] The annotation is omitted when the count is zero.
- [x] It appears in the default tree and the default quickfix only.
- [x] It is suppressed under `--all` and `--stale`: in both views the held-up work is either printed or the count is not part of that view's scope.
- [x] Entries follow the same rule.
- [x] In quickfix it is a suffix on the wait's location; it adds no extra location.
- [x] The text is plain; the `[?]` marker already carries the state and the count needs no colour.
- [x] When the wait is also stale, the order is `[stale: 73d]` then `[held up: 3]`.
- [x] This is display-only: it changes no selection, ordering or section predicate.
- [x] No template change is needed; the count is part of the task text the quickfix already carries.

## Open decisions

- [ ] Confirm that suppressing the count under `--all` is right. The alternative is to show it as a summary next to the work it summarises; the current decision is to show it only where the work is hidden.

## 0. Plan

- [x] Add this plan to the same branch.
- [x] Add the plan-deletion checkbox to both plans.
- [ ] Commit the plan.

## 1. Pure count

- [ ] Add `Tree::held_up(node) -> usize`: open descendant tasks, excluding the node itself and finished/cancelled tasks.
- [ ] Expose it through `Outline` for the parser-side tests.
- [ ] Tests: direct child; grandchild; nested wait; finished child ignored; finished subtree with an open grandchild counted; non-task bullets do not count; a wait with no held-up work returns zero.
- [ ] Commit.

## 2. Rendering

- [ ] Append `  [held up: N]` to a waiting node when the count is non-zero and the scope is the default `Actions` view.
- [ ] Suppress it under `Scope::All` and `Scope::Stale`.
- [ ] Add it to `Position.text` for the default quickfix.
- [ ] Keep the marker plain; no palette entry and no colour-only information.
- [ ] Order with the stale marker: `[stale: 73d]` first, then `[held up: N]`.
- [ ] Tests: default tree wait; default quickfix wait; `--all` absent; `--stale` absent; stale wait gets both markers; entry wait; filtered dossier.
- [ ] Commit.

## 3. Documentation

- [ ] `docs/subcommands/tasks.md`: explain the annotation, its count, and where it is suppressed.
- [ ] `README.md`: update the `bureau tasks` paragraph.
- [ ] `TASKS.md`: nothing to add if this ships; remove any leftover held-up idea.
- [ ] Commit.

## 4. Verification

- [ ] `just ci`.
- [ ] `just ci-full` if available.
- [ ] Default `tasks` tree and quickfix show the count on waits.
- [ ] `tasks --all` and `tasks --stale` do not.
- [ ] `NO_COLOR=1` and a pipe produce the same text.
- [ ] `:Bureau tasks` in Neovim shows the count; no template change.
- [ ] Commit any corrections.

## 5. Cleanup

- [ ] Delete this plan after the feature is implemented.
- [ ] Delete the stale-task plan after the feature is implemented.
