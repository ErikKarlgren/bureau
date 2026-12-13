# `bureau tasks`

## Purpose

List the tasks in a notes repository as a tree, grouped by what can be done
about them right now. It answers "what should I pick up next" without opening
an editor, and without the user having to keep tasks in any particular
section.

This command is **read-only**: it never writes a file, never stages anything
and never commits.

## Usage

```bash
bureau tasks [--filter [<pattern>]] [--menu] [--all | --stale] [--quickfix]
```

| Argument | Meaning |
|---|---|
| `--filter [<pattern>]` | With no pattern: the most recently modified dossier. With a pattern: the dossier whose name contains it (case-insensitive). If several match, the same picker `worklog` uses opens. Entries are never included in a filtered run. The pattern is a separate argument, as in `--filter auth`; `--filter` on its own takes the newest dossier. |
| `--menu` | Open that picker over every dossier instead of filtering. Cannot be combined with `--filter`: the two are mutually exclusive, and the parser rejects them together. |
| `--all` | Widen the listing to the work there is nothing to do about: the `FINISHED` section, for dossiers only, and the tasks a `[?]` is holding up, in `BLOCKED`. |
| `--stale` | List only tasks whose age is at least 30 days. It widens `BLOCKED` itself, so stale work under a wait is listed too, and it never prints `FINISHED`. Cannot be combined with `--all`: one widens the listing, the other narrows it. |
| `--quickfix` | Print one `path:line:column: text` location per task instead of the tree, for an editor's quickfix list. Selection, `--all` and `--stale` keep their usual meaning. |

No arguments: every source, `ACTIONABLE` and `BLOCKED` only, with `BLOCKED`
holding the `[?]` tasks on their own. A wait that hides open work is annotated
with how much it hides; `--stale` instead lists only the old work, and `--all`
prints the hidden branch without the annotation.

### Selection

The filter follows `bureau worklog`'s rule exactly, so the muscle memory
carries over:

| Invocation | Result |
|---|---|
| `bureau tasks` | every entry and every dossier |
| `bureau tasks --filter` | the newest dossier by modification time; the picker when several share that timestamp |
| `bureau tasks --filter auth` | the one dossier matching `auth`; the picker when several match |
| `bureau tasks --menu` | the picker over all dossiers |

`--filter` and `--menu` together are rejected by the parser before any dossier
is read: both answer "which dossier", and letting one silently win is how the
result came to depend on whether a pattern was attached. `--filter <pattern>`
that matches nothing is an error (`no dossier matches '<pattern>'`); `--filter`
with no dossiers at all is an error too. Every other outcome, including "the
selection has no tasks", prints a message and exits 0. An empty result is not a
failure.

## Output

```
=== ACTIONABLE ===
# 2026-09-20 (entry)
- [ ] start the migration

# 2026-09-21 (entry)
- [ ] ask Tom about the auth split

# 1234 - refactor authentication
- Random comment
  - [ ] Ask Tom how he'd do X
- [o] Split auth.rs into more modules
  - [o] Logic
- [.] Update docs
- [x] Create tests
  - [o] Data structures
    - [ ] "Evil" path: malformed data, etc


=== BLOCKED ===
# 1234 - refactor authentication
- [o] Split auth.rs into more modules
  - [?] API: waiting to talk with John about this
- [x] Create tests
  - [?] API: waiting to talk with John about this
```

With `--all`, the same output plus:

```
=== FINISHED ===
# 1234 - refactor authentication
- [x] Check current auth docs
- [o] Split auth.rs into more modules
  - [x] Data structures
- [x] Create tests
  - [o] Data structures
    - [x] Happy path
  - [x] Logic
- [-] Ask boss about task: nah, he's on vacation the whole month
```

`--all` widens `BLOCKED` at the same time. On its own, a wait is all the section
has to say; with `--all`, the work it is holding up is listed under it:

```
$ bureau tasks
=== BLOCKED ===
- [?] API: waiting to talk with John about this
```

```
$ bureau tasks --all
=== BLOCKED ===
- [?] API: waiting to talk with John about this
  - [ ] Regenerate the client
  - [o] Port the callers
```

### Stale and held-up annotations

Two annotations can follow a task's text. Both are preceded by **two spaces**,
so they read as a note about the line rather than as part of the task, and both
stay plain text when colour is off.

`[held up: N]` appears on a `[?]` line in the default view when the work under
the wait is hidden. It counts every unfinished task in the wait's subtree,
however deep: the wait itself and finished/cancelled tasks are not counted, and
a nested wait and its work are. The annotation is omitted when the count is
zero. It is deliberately absent under `--all`, where the work is printed, and
under `--stale`, which asks a different question.

`[stale: 73d]` appears on an open task that has not changed for 30 days or more.
A task's age is the age of its newest bullet: the task's own line or any bullet
below it, task or non-task. Work on a subtask therefore keeps its parent fresh,
and a stale child can still be marked under a fresh parent. Entries never use
blame: every task in an entry has the entry's date as its age. Finished tasks
are never stale.

A dossier with uncommitted changes is not blamed, so its tasks have no ages and
no stale markers until the changes are committed. An untracked note, or a
repository with no `HEAD`, is treated the same way. Colour only repeats what
the text says: the stale annotation is bold yellow in the tree and plain in
quickfix; the held-up count is drawn the same way.

If a wait is both stale and hiding work, the stale annotation comes first:

```text
- [?] API: waiting on John  [stale: 73d]  [held up: 2]
```

`--stale` keeps only the stale tasks. It widens `BLOCKED` itself, so stale work
under a wait is listed even when the wait is fresh; the fresh wait then prints
as context without an annotation:

```text
$ bureau tasks --stale
=== BLOCKED ===
# 1234 - refactor auth
- [?] API: waiting on John
  - [ ] Port the callers  [stale: 70d]
  - [ ] Regenerate the client  [stale: 65d]
```

Without `--quickfix`, the stale tree keeps its sections. Entries stay first,
oldest date first; dossiers follow by their oldest stale task, ties broken by
the number of stale tasks and then by name. `--stale --quickfix` prints one
location per stale task, oldest first, and ignores the sections: the quickfix
list is a queue, and the task marker still says whether a location is work to
do or a wait to chase.

A stale run whose sections are all empty prints exactly:

```text
No stale tasks
```

`--stale` and `--all` are rejected together. `--filter` and `--menu` still
select one dossier, and only that dossier is blamed.

### Shape rules

- Sections print in the order `ACTIONABLE`, `BLOCKED`, `FINISHED`. A section with
  nothing in it is not printed at all.
- `--all` widens `BLOCKED` as well as adding `FINISHED`: a `[?]` is listed on
  its own, and the work it is holding up is listed under it. A `[?]` nested
  further down is a wait in its own right, so it is listed either way, together
  with the chain of tasks that reaches it. The held-up count is not printed in
  this wider view: the work it would count is already there.
- `FINISHED` is a dossiers-only section. A finished task in a daily entry is
  never printed, with or without `--all` or `--stale`; entries appear in `ACTIONABLE` and
  `BLOCKED` and nowhere else. Daily entry tasks are meant to be closed the day
  they are written, so a finished one is a leftover rather than history worth
  keeping a listing of.
- Each source (entry or dossier) that has something to show is printed once per
  section, as `# <heading>` followed by its tree and any note headings that
  apply to it.
- Spacing: a section rule is glued to the first source printed under it; every
  source after that — entry or dossier alike — is set off by one blank line.
  Two blank lines separate the sections, which is what tells a new section from
  a new dossier.
- Entries first, oldest date first: the entry that has been open longest is
  the work to pick up first. Then dossiers, most recently modified first, file
  name ascending as the tiebreak (a fresh `git clone` stamps every file with
  one time, so the tiebreak decides the whole order there). A dossier whose
  modification time cannot be read sorts after the ones that have one. In a
  stale run, entries stay first and dossiers follow by their oldest stale task,
  then by the number of stale tasks and finally by name.
- Annotations follow a task's text after two spaces. A wait in the default view
  says `[held up: N]`; an open task says `[stale: 73d]` when it is at least 30
  days old. When both apply, stale comes first. The note itself is never
  changed, and `--quickfix` carries the same text.
- Source headings: an entry is `# YYYY-MM-DD (entry)`, a dossier is its file
  name without the extension. A note's own `##` and deeper headings print as
  context where a task under them prints; see [Headings](#headings).
- Indentation in the output is two spaces per level, regardless of how the
  input was indented.
- Every printed task keeps **its own marker**, even when that marker does not
  match the section it is helping to explain: `- [o] Split auth.rs into more
  modules` appears under `BLOCKED` because it is the ancestor of a waiting
  task, and still reads `[o]`. A numbered task keeps its own number as well;
  see [What counts as a task](#what-counts-as-a-task).
- A non-task bullet prints only when a task below it is printed, as
  `- <original text>` (or `1. <original text>`) with no task marker. That
  applies at any depth, including a run of them:
  ```markdown
  - Random message
    - Some context
      - [ ] Random task
  ```
  prints all three lines.
- Nothing is printed for its own sake. Every line is either a task that belongs
  to the section, a link in the chain to one, or a heading that contains one,
  so a sibling of a printed task is never printed just to show that it exists.
- A dossier that only has finished tasks prints nothing without `--all`: its
  non-finished task list is empty, so it has nothing to show. With `--all` it
  prints its closed tasks like any other dossier. This is deliberate: seeing a
  dossier that can be sealed is useful, and it is the pressure that will
  justify `bureau seal` later (see `TASKS.md`).

### Headings

ATX headings from `##` down are part of the listing. A heading prints only in a
section where a task under it prints: if `## foo` has no blocked task, it does
not appear under `=== BLOCKED ===`. The source `#` line is not a note heading;
a level-1 heading in the file is ignored because the source heading already
names it.

A heading is a hard section boundary. Bullets after it start a new task tree,
however deeply they are indented, so a heading never appears in the middle of a
task tree. This is the same rule `bureau report` uses for an entry's sections.

A few template headings are omitted when they are the only outermost group in
a source and section, because then they do not distinguish where the work
sits:

| Heading | Hidden when it is the only group in |
|---|---|
| `## Pending` | `ACTIONABLE`, `BLOCKED` |
| `## Completed` | `FINISHED` |
| `## Notes` | an entry (`ACTIONABLE`, `BLOCKED`) |

The rule is deliberately narrow. It applies only when the heading is the only
outermost heading with printed tasks and there are no printed tasks outside
headings. A second group keeps it: `## Pending` prints if `## Bugs` also has
something to show. Deeper headings (`###`, `####`, …) are never hidden by this
rule, so a sole `### before the trip` still prints; a dossier's `## Notes` and
any other heading you add also print even when they are alone. The table is
`HIDDEN_WHEN_ALONE` in [`src/tasks.rs`](../../src/tasks.rs), so changing the
convention is one line there. The rows are independent: `## Pending` still
prints under `FINISHED` when it holds a finished task, because that case is not
in the table.

For example, with `## Pending` holding two phases and `## Completed` holding
one:

```markdown
## Pending
### before the trip
- [ ] renew passport
### during the trip
- [ ] book restaurant

## Completed
### before the trip
- [x] buy suitcase
```

`bureau tasks --filter trip` prints:

```text
=== ACTIONABLE ===
# Trip
### before the trip
- [ ] renew passport
### during the trip
- [ ] book restaurant
```

The `## Pending` line is gone, but both phases are kept. With `--all`,
`FINISHED` prints the completed phase without `## Completed`. Adding
`## Bugs` with a task brings `## Pending` back, because the two groups now
distinguish where the work lives.

### Empty state

When every printed section would be empty, the tree view prints exactly:

```
No actionable tasks
```

(no trailing full stop). That covers a repository with no notes at all, and a
repository whose dossiers only hold finished tasks. With `--all` the
`FINISHED` section counts, so this line appears only when no dossier has
anything unfinished and no entry has anything at all — an entry holding nothing
but finished tasks prints this line, because those tasks are not shown
anywhere either.

A stale run with nothing stale prints exactly:

```
No stale tasks
```

`--quickfix` has no empty message: it prints nothing on stdout and exits 0, so
a pipe never carries a line that is not a location.

### Quickfix output

`--quickfix` turns the same selection and the same section predicates into one
location per task:

```text
$ bureau tasks --quickfix
entries/2026-09-20.md:3:1: - [ ] start the migration
dossiers/1234 - refactor authentication.md:12:1: - [o] Split auth.rs into more modules
dossiers/1234 - refactor authentication.md:20:3: - [ ] "Evil" path: malformed data, etc
dossiers/1234 - refactor authentication.md:9:3: - [?] API: waiting to talk with John about this
```

Each line is:

```text
path:line:column: text
```

- `path` is relative to the repository root and uses `/` on every platform,
  exactly as `bureau doctor` prints it.
- `line` is the 1-based line the bullet was read from.
- `column` is the **1-based byte column of the bullet's list marker**: the `-`,
  or the first digit of a numbered marker such as `1.`. It is counted in bytes,
  like an editor's `%c`: a tab before the task counts as one byte, not as the
  four display columns the nesting rule gives it. This is why a nested task can
  say `:3:` while the listing prints it two spaces in.
- `text` is the task as the listing prints it, at no indentation and with no
  colour, including any `[stale: 73d]` or `[held up: N]` annotation:
  `- [ ] …`, `1. [o] …`, and so on. The marker is what says which section the
  task belongs to.

Only tasks that belong to a section are locations. The ancestors and note
headings that give the tree its shape are context, so they are left out; a
finished parent that is only the way to an open child is left out too. The
path rules are the listing's as well: a closed subtree under a closed task with
open work below it is not walked into, so it is not a set of locations either.
Entries still have no `FINISHED` tasks, with or without `--all` or `--stale`.

The order is the listing's order with the chrome removed: sections print in
`ACTIONABLE`, `BLOCKED`, `FINISHED` order; within a section the sources keep
their usual order (entries oldest first, then dossiers most recently modified
first); within a source the tasks are in document order. The sections do not
print their `=== … ===` rules or the `# <source>` headings, because those are
not locations.

`--stale --quickfix` is the exception: it drops the section order and prints
every stale location oldest first, then by path and line. The stale annotation
is part of each location's text, so the list is both the queue and its ages.

`--filter` and `--menu` select a dossier exactly as they do for the tree, so a
filtered quickfix run contains only that dossier's locations. An unreadable note
is still a warning on stderr and does not stop the others.

The location is cyan on a terminal and plain in a pipe, like doctor's
`path:line:column:`; the task text is never painted. `NO_COLOR` and `TERM=dumb`
turn the colour off as usual.

For Vim or Neovim, from the repository root:

```vim
:cexpr system('bureau tasks --quickfix')
```

The lines fit an `errorformat` with `%f:%l:%c:%m` (Vim's default pattern set
already contains compiler-style patterns; if yours does not, add it). Running
from the repository root is what makes the relative paths resolve.

The `.nvim.lua` written by `bureau init` also defines `:Bureau tasks` and
`:Bureau tasks-telescope`: the first fills and opens the quickfix list, the
second opens a Telescope picker without touching it, and both accept `--all` or
`--stale`. See [`init.md`](init.md).

## Colour

Colour is an aid to scanning, never a carrier of information. Every hue repeats
something the line already says, so a run with colour off loses nothing but the
emphasis, and prints byte for byte what it printed before colour existed.

| Line | Drawn in |
|---|---|
| `=== ACTIONABLE ===` | bold blue |
| `=== BLOCKED ===` | bold magenta |
| `=== FINISHED ===` | bold green |
| `[ ]` in `ACTIONABLE` | blue |
| `[.]` and `[o]` in `ACTIONABLE` | cyan |
| `[?]` in `BLOCKED` | magenta |
| `[x]` and `[-]` in `FINISHED` | green |
| `# <heading>`, entry or dossier | bold, no hue |
| `## <heading>` and deeper, from the note | plain |
| every other task line | dim |
| a bullet with no marker | dim |
| `[stale: 73d]` | bold yellow |
| `[held up: N]` | bold yellow |
| `path:line:column:` in `--quickfix` | cyan |
| the task text after that location | plain |
| `No actionable tasks` and `No stale tasks` | plain |

**Only the source heading is bold.** The `# <heading>` line is generated by the
command and identifies the source; headings from the note are content, so they
print as written, with no hue or attribute. The `#`s still carry their level.

Three things about that table are worth spelling out.

**A section colours its own markers.** That is a question about the marker, not
about the section's match predicate. Only `[?]` is magenta in `BLOCKED`: the
branch `--all` adds is dim, even though the section's predicate calls every task
in it a match. Since the rule never asks whether a line matched, it never has to
look at the tree, and a task that appears in two sections can legitimately be
coloured in one and dim in the other.

**The hue goes on the marker alone.** A task reads as a coloured marker rather
than a coloured sentence, and its text keeps the terminal's own foreground, so
colour survives long task text and copy-paste. The exception is the dim
register, which is about a line's place in the listing rather than about its
marker, and covers the whole line.

**The stale annotation is not a section marker.** It is drawn bold yellow
wherever a stale task prints, even on a line the section is only using as
context, and it is appended after the task text rather than around a marker.
The held-up annotation is bold yellow in the tree for the same reason: the
`[?]` already carries the state, but the count is a warning that work is
hidden. In quickfix both annotations are plain.

**The palette is the eight basic `ANSI` colours**, plus the bold and dim
attributes: no 256-colour, no truecolor, and no bright slots, so the terminal's
theme decides the shades. Blue, cyan, magenta, green and yellow are used.
`[.]` and `[o]` share a hue on purpose: both mean the work has been started, and
the marker itself is what tells them apart.

### When colour is off

Colour is for a person reading a terminal, so it is left out entirely — no hue,
no bold, no dim — when standard output is not a terminal, when `NO_COLOR` is set
to anything non-empty, and when `TERM=dumb`. Nothing prints differently: the
text is exactly the text of a plain run.

## Grammar

### What counts as a task

A task is a bullet whose text starts with a marker:

```
^ [ \t]* ( "-" | <digits> ( "." | ")" ) ) [ \t]* "[" <symbol> "]"
```

- Leading whitespace before the list marker is allowed and ignored for this
  test.
- A list marker is `-`, or a run of digits followed by `.` or `)`: `1. [ ]`,
  `2) [ ]` and `10.[ ]` are all tasks.
- Any run of spaces and tabs between the list marker and the task marker is
  accepted, so `- [x]`, `-[x]`, `1. [x]` and `1.[x]` are the same task. This is
  more permissive than CommonMark on purpose: hand-written notes should not
  need to match a strict renderer to be picked up.
- A digit straight after a numbered marker is prose, not a marker:
  `1.5 million` and `1.2.3 notes` stay text. Any other tight form is read as a
  bullet (`-message`, `1.message`), and `bureau doctor` warns about the missing
  space because a Markdown reader shows those lines as text.
- The marker has to start the bullet text. `- I should check [x] later` is
  prose, not a task.
- A bare `-` or `1.` with nothing after it is nothing at all, and is ignored
  like any other non-bullet line.

A numbered task prints with the number it was written with. Filtering a section
never renumbers the rest, so a listing that leaves `2.` out can show `1.` and
`3.` side by side. A tight marker is printed with the space it should have had:
`-message` prints as `- message`, and `1.message` as `1. message`.

| Symbol | State | Section |
|---|---|---|
| `[ ]` | not started | `ACTIONABLE` |
| `[.]` | in progress | `ACTIONABLE` |
| `[o]` | almost done | `ACTIONABLE` |
| `[?]` | on wait | `BLOCKED` |
| `[x]` | done | `FINISHED` |
| `[-]` | cancelled | `FINISHED` |

A `[?]` task belongs to `BLOCKED` alone, even though there is still work to do
on it: `ACTIONABLE` is the list of things that can be picked up, and something
waiting on somebody else is not one of them. Neither is anything under it,
which is why that branch takes `--all` to be listed at all, and `--stale` when
only its old part is wanted.

Any other symbol (`[!]`, `[>]`, `[X]`, …) is not a recognised marker, so the
bullet is treated as prose and ignored. Nothing is reported about it: this is a
listing, not a linter. `bureau doctor` is where an unrecognised marker is
reported.

### What counts as a heading

A heading is an ATX heading at column 0:

```text
^ "#"{1,6} ( " " | "\t" | end-of-line )
```

One to six `#`s, then either the end of the line or a space or tab. An indented
heading, or seven or more `#`s, is prose. An optional closing run of `#`s is not
part of the heading text. Levels may skip: a `####` under a `##` is allowed and
keeps its own level in the output. The file's own `#` title is not a section,
because the source heading already names the file.

```markdown
## Pending
### before the trip
- [ ] pack
```

`## Pending` is a section and `### before the trip` a subsection. A heading
prints only when a task under it prints in that section; a heading with no task,
or whose tasks all belong to other sections, is left out entirely. See
[Headings](#headings) for the generic headings that are hidden when they are
the only group.

### What counts as a parent

Nesting comes from comparing indentation, never from a width:

> A bullet nests into the nearest bullet above it that is indented **less**
> than it is. A bullet indented **the same** as one above it is that bullet's
> sibling, and closes off everything deeper.

No width is assumed and none is rounded to a level. Two spaces, four, six, a
tab or an odd number of columns all mean the same thing — deeper than the last
one, or level with it — so a file indented four spaces and a file indented two
nest identically, and a file that uses both is read as it looks. Indentation is
counted in columns, with a tab advancing to the next multiple of 4 so that tabs
at least compare sensibly against spaces.

Depth is relative, not absolute: within one heading section, the shallowest
bullet is a root whatever its indentation. A heading ends the current section,
so a bullet after it starts a new tree however deeply it is indented; other
non-bullet lines are ignored for nesting, so a continuation line under a task
does not disturb it.

The comparison is what keeps a family of bullets at one indentation flat. Four
spaces is not "two levels"; it is simply deeper than the bullets above, so both
of these print the same way:

```markdown
- [ ] a
- [ ] b
    - [ ] c
    - [ ] d
```

```markdown
- [ ] a
- [ ] b
  - [ ] c
  - [ ] d
```

Were each bullet's depth counted off in fixed steps, the second bullet at a
given indentation would find itself one level deeper than the first, and the
list would staircase.

### Records

A bullet's text is everything after its marker, with one leading space removed
if there is one. The text may be empty, which is what the dossier template
leaves behind in a fresh file; such a task is listed as `- [ ]` and is
otherwise a task like any other.

Multi-line bullets are **out of scope for v1**, and the spec does not pretend
otherwise: `- [ ] Do the thing` followed by an indented continuation line
prints `- [ ] Do the thing`, and the continuation is dropped. Continuation
lines never disturb the tree, and a continuation whose text looks like another
bullet is a new node, because v1 has no way to tell the two apart.

## Classification

State predicates:

- **open**: `[ ]`, `[.]`, `[o]`, `[?]`
- **finished**: `[x]`, `[-]`
- **waiting**: the marker is `[?]`
- **blocked**: waiting, or under a task that is
- **stale**: open, and at least 30 days since the newest bullet in its subtree
- **held up**: an unfinished task below a waiting task, at any depth

The first two are read off a marker and the last three are not. `waiting` is
exactly the `[?]` marker. `blocked` is derived: a task is blocked when it is
`[?]`, or when any of its ancestors is. A `[?]` task is therefore open *and*
blocked, which is what keeps it out of `ACTIONABLE`, while `BLOCKED` is where
the wait itself is listed.

`waiting` and `blocked` are kept apart because `BLOCKED` is about the waits you
can chase, not about the work they are holding up. The two differ only for a
task nested under a `[?]`, and that difference is exactly what `--all` and
`--stale` ask for. `stale` is a filter over the task itself: it changes what
matches, not which section a task belongs to. `held up` is not a section at
all; it is the count on a wait whose subtree the default view hides.

Section predicates. A *match* is what a section is about; the next subsection
turns matches into printed lines:

| Section | A task matches when |
|---|---|
| `ACTIONABLE` | it is open and not blocked |
| `BLOCKED` | it is waiting; with `--all` or `--stale`, it is blocked |
| `FINISHED` | it is finished **and** it has no unfinished descendant |

A task's marker is a statement about *that task*, and each section takes it at
face value. `- [.] Implement feat A` with `- [x] Do X` and `- [x] Do Y` under it
is still work in progress, because `A` is more than `X` plus `Y`, and it is
still listed even when the only thing left under it is blocked. What a marker
does not do is decide what is below it: a closed child never prints in
`ACTIONABLE`, and neither does anything under a `[?]`.

The `FINISHED` row is the one place that is not "it is finished". A finished
task with unfinished work below it is excluded from `FINISHED` outright, and
this is an exception to every other rule rather than a consequence of one:

> A finished task with at least one unfinished task anywhere below it is never
> printed in `FINISHED`, not even as the ancestor of a match.

So `- [x] Create tests` does not appear in `FINISHED` while
`- [o] Data structures` hangs below it, and `- [x] Data structures`, which would
qualify on its own, disappears along with it. It appears in `ACTIONABLE` instead,
as the ancestor of the work that is left. The same goes for a `[-]` task, and
for one whose unfinished descendant is several levels down, not just a direct
child.

`FINISHED` is the only section that turns a task away because of what is below
it. In `ACTIONABLE` and in `BLOCKED` a finished task is let in for exactly that
reason — it is the context for the work left under it — and its own marker is
printed unchanged. A finished task with nothing unfinished below it has no such
reason, so those sections do not print it at all; `--all` is how closed work is
asked for, and `FINISHED` is where it is printed. `--stale` never prints
`FINISHED`: a finished task is not stale.

### Rendering a section

One rule covers all three sections, and decides every case below:

> Print every node that matches the section's predicate, and every ancestor of a
> match. Nothing else.

Ancestors print whether or not they are tasks: a non-task ancestor prints as
`- <its text>` with no marker, which is what keeps a note that groups tasks
readable. A match with no ancestor above it is a line on its own.

The rule never looks sideways and never looks down from an ancestor, and both
halves show: an ancestor that is only context prints as a single chain down to
the match, and nothing that is not on such a chain appears at all. Headings are
applied after this walk: a heading prints when a line from its subtree survives.

There is one more thing the rule is not free to do, and it is where an
implementation is most likely to go wrong: `FINISHED` does not walk *through* a
task it has excluded. `- [x] Data structures` under `- [x] Create tests` matches
the predicate on its own, and is still never printed, because every path to it
runs through a task the section refuses to show. So a closed subtree appears
only when the whole chain above it qualifies, and once an `ACTIONABLE` or `BLOCKED`
match is taken out, nothing below it can put it back.

Worked through in `ACTIONABLE` for the dossier at the top of this document:

- `- [o] Split auth.rs` matches (it is open), so it prints. Its child
  `- [o] Logic` also matches, so it prints too, indented under it. Its other
  child `- [x] Data structures` does **not** match — it is closed — so it is
  not printed, and nothing under it is either.
- `- [x] Create tests` is closed, so it does not match. Its child
  `- [o] Data structures` is open, so it matches, and that makes its parent an
  ancestor of a match. So `- [x] Create tests` prints as a bare `- [x] …` line
  with only the chain below it that leads to open work:
  `- [o] Data structures`, then `- [ ] "Evil" path: …`. The finished
  `- [x] Happy path` next to it is not printed.
- `- Random comment` is not a task and never matches, but it is the ancestor of
  `- [ ] Ask Tom…`, so it prints and brings that one line with it.
- `- [?] API: waiting to talk with John about this` is missing from all of the
  above. It is open, but it cannot be worked on, and `ACTIONABLE` is not the
  list of everything unfinished: it is the list of what can be picked up. Its
  parent stays, because the marker that is blocked is the child's and not the
  parent's.

Worked through in `BLOCKED`: `- [o] Split auth.rs` is not blocked but is the
ancestor of `- [?] API…`, so both print, and `- [o] Logic` — a sibling of the
wait — does not. So `Split auth.rs` is the one task in the example that
is listed in every section it could be: `ACTIONABLE` for its own sake, `BLOCKED`
for its waiting child, and `FINISHED` as the ancestor of a closed one.

Worked through in `FINISHED`, with `--all`: `- [x] Check current auth docs`
matches and prints alone. `- [o] Split auth.rs` is the ancestor of the match
`- [x] Data structures`, so both print; the ancestor is a `[o]`, and it is the
`[x]` underneath that matched. `- [x] Create tests` is not printed at all: it
has unfinished work below it, so the exception takes it out of the section, and
the closed tasks under it go with it. It appears in `ACTIONABLE` instead, as the
ancestor of what is left — and there `- [x] Data structures` is missing from
under it, while in `FINISHED` the same task is present. Same task, opposite
treatment, because the two sections ask different questions.

### What is deliberately absent

The rule above means a section can be much shorter than the part of the file it
came from, and the gaps are the design, not a bug:

- No closed task appears in `ACTIONABLE` or in `BLOCKED`, at any depth, even when
  the task above it is open or blocked. Finishing `- [x] Data structures` makes
  it vanish from the listing rather than sit there as a tick; `--all` is how you
  ask for closed work.
- Nothing below a `[?]` appears in `ACTIONABLE`, at any depth, because being
  under a block is what blocked means. It is not listed under `BLOCKED` either:
  that section is about the waits themselves, so the work a wait is holding up
  is hidden until `--all` or `--stale` asks for it. The task *above* the block is a
  different matter: it is open, it is not blocked, and it prints as a line of
  its own, since the only thing that could print under it is the blocked work.
- `--all` does not put finished work into `BLOCKED`, even when it sits inside a
  blocked branch: a closed task is listed in `FINISHED` or nowhere, at either
  width.
- `--stale` does not put stale work into `ACTIONABLE` when it sits under a
  wait. It widens `BLOCKED` instead, so the wait prints as context and the
  stale branch below it is listed there.
- A wait's `[held up: N]` is not printed under `--all` or `--stale`: the first
  prints the work, and the second is about age rather than about what is
  hidden.
- A finished task in an entry is not printed. `FINISHED` covers dossiers only:
  the section exists to show work that is worth reviewing later, and a ticked
  line in a day's notes has already served its purpose. Nothing is lost by it
  either way, since the entry itself is the record.
- No sibling is ever printed to "give context". Every printed line is either
  actionable in this section or a link in the chain to something that is.
- A `[x]` or `[-]` parent of unfinished work prints as an ancestor in `ACTIONABLE`
  and `BLOCKED` with its `[x]` marker intact. That is not an oversight: the
  marker is kept (see the shape rules) precisely so a line that looks out of
  place can be told apart from a mistake.
- In `FINISHED`, a closed task with unfinished work below it is skipped, and so
  is every closed task below *it*. A closed subtree inside an unfinished one is
  therefore never shown anywhere, which is the one place this command loses
  information rather than filtering it: the section would have to contradict
  its own name to show it.
- A non-task bullet is printed only when a task below it is printed. An
  annotation under a task, with no task of its own below it, is not printed.

## Sources

| Directory | Heading | Sort key |
|---|---|---|
| `entries/*.md` | `YYYY-MM-DD (entry)` | the date in the file name, oldest first |
| `dossiers/*.md` | file stem | modification time, newest first, then file name; in `--stale`, the oldest stale task |

Both directories are optional; neither existing is simply "no sources". A file
whose name is not a date in `entries/`, or not `.md`, is skipped. A file that
cannot be read -- a permission error, a broken symlink, a directory that
happens to end in `.md` -- is skipped with a warning, so one bad note does not
hide every other one. Nothing is read outside those two directories.

**Sealed dossiers are skipped, always.** A dossier whose YAML frontmatter has a
`sealed:` field is never read, not even with `--all` or `--stale`. `bureau seal` does not
exist yet; the check is written now, in one predicate at the file-discovery
layer, so that adding the command later cannot accidentally expose sealed
notes.

## Modules

| File | Change |
|---|---|
| `src/tasks.rs` (new) | markers, indentation, the tree, headings, the predicates, the renderer, and the line and byte column each node was read from. Pure functions over `&str`, in the style of `src/worklog.rs` |
| `src/heading.rs` (new) | ATX heading parsing, shared with `bureau report` |
| `src/commands/tasks.rs` (new) | root, file discovery, reading, selection, the tree and quickfix renderers, the blame provider, printing. The `run` / `run_in` split from `src/commands/worklog.rs` |
| `src/git.rs` | `blame_dates` reads `git blame --line-porcelain -w` into one author date per line; `dirty_names` batches the uncommitted check |
| `src/cli.rs` | `Command::Tasks(TasksArgs)` and the args structs |
| `src/commands/mod.rs` | one `match` arm |
| `src/commands/sources.rs` (new) | `read_markdown(dir)`, `by_recency`, `relative`, `file_name` and the sealed check, moved out of `src/commands/worklog.rs` and shared |
| `src/commands/paths.rs` | nothing new unless a heading constant is needed |
| `src/style.rs` (new) | the palette, the marker rule, the stale annotation's warning hue and the decision to draw at all. Pure except for reading the environment and `stdout` |
| `README.md` | the `bureau tasks` paragraph, matching this spec |

The split is the one the crate already uses: `tasks.rs` holds the fiddly parts
as pure functions so they can be tested without a filesystem, and
`commands/tasks.rs` holds the IO at the edge. `src/tasks.rs` does not read
files and does not print.

Data model, as a sketch rather than an interface to freeze:

```rust
enum State { Todo, Doing, Almost, Waiting, Done, Cancelled }

struct Node {
    marker: Option<State>,   // None for a non-task bullet
    text: String,
    line: usize,             // 1-based, absolute in the file
    column: usize,           // 1-based byte column of the '-'
    children: Vec<usize>,    // indices into the arena
}
```

An arena with indices sidesteps the borrow checker for a tree that is built
top-down and read bottom-up, and it keeps every rule a plain function of
`(tree, predicate)`. The marker is kept on every node, including the ones that
are only printed as ancestors. A second pass folds each subtree's newest bullet
into a per-node age; the held-up count is a walk of the same children. Neither
needs a second parse of the note.

The outline wraps that: a file is split at its headings into blocks, each block
keeps the heading path above it and its own `Tree`. A heading is a boundary, so
the tree inside a block never sees a bullet from another block.

## Tests

### Pure (`src/tasks.rs`)

- Markers: all six, plus the spacing variants `-[x]`, `-  [x]`, `-\t[x]`, plus
  `- I should check [x] later` staying prose and `[X]` staying prose.
- Nesting: two, four, six, eight and odd-width indentation all nesting one
  level; tabs; bullets sharing an indentation staying siblings at any width
  (the staircase regression); blank lines and continuation lines not
  disturbing the tree; a file whose shallowest bullet is indented still
  starting at the root.
- Empty text: `- [ ]` is a task that prints as `- [ ]`.
- Classification, one test per section predicate, including the cases the spec
  calls out by hand: a `[x]` with unfinished work below it staying out of
  `FINISHED` and printing in `ACTIONABLE` as an ancestor, a closed task under that
  excluded one staying out of `FINISHED` too, a closed task with a closed child
  matching normally, a closed child of an open task not printing at all, a
  chain of non-task ancestors printing, and a non-task annotation under a task
  not printing.
- The breadth of `BLOCKED`: a `[?]` printing on its own while `--all` prints the
  branch it holds up, a `[?]` nested under a `[?]` printing with the chain that
  reaches it at either width, and a closed task inside a blocked branch staying
  out of `BLOCKED` at either width.
- Rendering: a fixture holding every branch of the example dossier, compared
  section by section. It is the regression test for the format, and it is the
  test that would have caught printing `- [x] Create tests` under `FINISHED`.
- Outline: headings print only in the section with a task under them;
  `## Pending` hides under `ACTIONABLE` and `BLOCKED` but not `FINISHED`;
  `## Completed` hides under `FINISHED` but not the other sections; `## Notes`
  hides only in entries; a second outermost group keeps a hidden heading; a
  `###` heading survives even when it is the only group; a heading is a task
  boundary; tasks before the first heading keep a sole generic heading visible;
  a closing `#` run and a tab after the opening `#`s are still the same heading;
  `--all`'s wider `BLOCKED` branch still hides a sole `## Pending`; and a
  heading with no printed task is absent.
- Determinism: two dossiers with one modification time sort by name.
- Quickfix positions: `Node` line and byte column across a title, blank lines,
  two heading blocks and CRLF; a tab counts as one byte even though nesting
  counts it as four; only section matches are positions, so an ancestor that is
  not the section's subject is absent; entries have no `FINISHED` positions.
- Stale ages: a 30-day task is stale and a 29-day one is not; a newer child or
  non-task bullet keeps its parent fresh; a stale child under a fresh parent is
  marked on its own line; a finished task is never stale; a uniform entry date
  marks every task; the future clamps to zero; the oldest stale age and count
  are reported for ordering.
- Annotations: the marker follows two spaces; the stale marker is bold yellow
  and the text stays plain; a wait with hidden work says `[held up: N]`, also
  bold yellow, and the count excludes the wait and finished tasks, includes
  nested work, and is suppressed under `--all` and `--stale`; stale comes
  before held-up.
- Colour in the renderer: a coloured run paints the marker and leaves the text
  alone, dims a line that is only there for context, dims a bullet with no
  marker, and with colour off produces exactly the plain lines.

### Colour (`src/style.rs`)

- Which markers each section hues, and that a section's other marker states take
  no hue, so `--all`'s branch of `BLOCKED` is context rather than a wall of
  magenta.
- That a pipe, `NO_COLOR`, and `TERM=dumb` each turn colour off, as a plain
  function of those three facts.
- That the palette draws with the basic `ANSI` slots and the two attributes,
  with no bright slot and no truecolor in it.

### Command (`src/commands/tasks.rs`)

- A missing `dossiers/` or `entries/` directory is not an error.
- A dossier with `sealed:` frontmatter is absent, with and without `--all`.
- The filter, the menu and the newest-dossier rule, driven the way
  `worklog.rs` drives them today (the picker is not exercised).
- Empty state prints `No actionable tasks` and exits 0.
- A dossier with only finished tasks appears with `--all` and not without.
- A `[ ]` under a `[?]` is absent from the whole run without `--all`, and listed
  under `BLOCKED` with it.
- The default tree and quickfix put `[held up: N]` on a wait; `--all` prints the
  work without the count.
- A stale dossier task carries `[stale: 73d]` in the tree and quickfix; a dirty
  dossier is not blamed; a finished-only dossier is not blamed; entries use the
  entry date; the stale empty state says `No stale tasks`.
- `--stale` widens `BLOCKED`, includes stale work under a fresh wait, keeps
  entries first and orders dossiers by oldest stale task; `--stale --quickfix`
  orders every location oldest first.
- A real blame run marks an old line and leaves a new one alone.
- An entry with finished tasks in it prints nothing for them, with `--all` set,
  while its unfinished tasks still print.
- A dossier's own headings reach the output, with the generic ones hidden when
  they are the sole group; a dossier keeps `## Notes`; an entry hides
  `## Notes` while it is alone and shows it when another section has tasks.
- A coloured run puts the section hue on the section rule, bold on the source
  heading, the hue on the marker alone, and dim on the line above a match;
  headings from the note stay plain.
- `--quickfix` prints one location per matching task in the listing's section,
  source and document order; ancestors and note headings are absent; `--all`
  adds `FINISHED` and widens `BLOCKED`; finished entry tasks stay hidden; a
  filtered run contains one dossier; the empty view prints nothing; the location
  is cyan in a coloured run and the task text is not painted.

`run_in` takes the root, the args, the palette, the day, the blame provider and
the picker, so these run against a scratch directory; the test module's
four-argument helper fills in a fixed day and an empty history. The `Scratch`
helper lives in the shared test module.

## Manual check

```bash
just ci          # portable: format, check, lint and tests
just ci-full     # adds the Lua, spelling and workflow checks
cargo run -- tasks
cargo run -- tasks --all
cargo run -- tasks --filter auth
cargo run -- tasks --quickfix
cargo run -- tasks --stale
cargo run -- tasks --stale --quickfix
cargo run -- tasks --all --stale       # rejected by the parser
cargo run -- tasks --quickfix | cat    # plain: no escapes reach a pipe
cargo run -- tasks | cat               # plain: no escapes reach a pipe
NO_COLOR=1 cargo run -- tasks          # plain, in a terminal
```

## Out of scope

- Writing, ticking, reordering or editing tasks. `bureau tasks` only reports.
- Treating `## Pending` / `## Completed` as task state. Headings are display
  context only: a task is classified by its marker, so a `[x]` under
  `## Pending` is still finished and a `[ ]` under `## Completed` is still
  actionable. The generic headings are hidden only when they are the sole
  group; they never change what is listed.
- Sealing dossiers (`TASKS.md`).
- Styling the rest of the CLI. `bureau tasks` has its own palette (see
  [Colour](#colour)); `bureau report` reuses it for its headings and `bureau
  new` paints the path it reports in cyan, but a shared convention across every
  command is a separate decision.
- Forcing colour through a pipe: `bureau tasks | less -R` gets plain text,
  because there is no `--color` flag and no `CLICOLOR_FORCE` yet.
- Windows consoles that do not understand `ANSI` escapes. Colour is written
  wherever a terminal is attached; enabling virtual terminal processing on a
  legacy `conhost` needs a platform call that `std` does not make.
- Filters over entries, over task text, or over the other states (`--pending`,
  `--blocked`, `--finished`). `--stale` is the one state filter.
- Statistics. "18 of 20 done" per dossier is a nice idea and nothing in the
  design blocks it later, but v1 prints tasks and no numbers (`TASKS.md`).
