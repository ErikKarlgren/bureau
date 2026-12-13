# Tasks

## new

- [ ] `bureau new dossier`: after creating a new dossier, run `bureau worklog`, add the message "created dossier", and link this new dossier to today's entry. If the latter doesn't exist, simply create it then.
      - By "run `bureau worklog`" I mean doing so without shelling out

## tasks

- [ ] When `bureau seal` lands, `bureau tasks` must warn about dossiers whose
      tasks are all finished, since those are the ones that can be sealed.
      Until then, `--all` lists them with no hint at all. The check for a
      `sealed:` frontmatter field is already written and already skips those
      dossiers, so `bureau seal` only has to write the field.
- [ ] `bureau tasks` statistics: count pending / blocked / finished tasks per
      dossier and per entry, so a dossier can read as "18 of 20 done" instead
      of only listing what is left. Keep it out of v1: print tasks, no numbers.
      The tree already keeps a marker on every node, so this is a counting pass
      over data the parser has anyway.
- [ ] `bureau tasks` blame cache: exact stale ages cost one `git blame` per open
      dossier. Cache the per-line author dates by content hash under
      `.git/bureau/ages` (disposable, never committed), so only changed
      dossiers are blamed again. Add it when the blame phase exceeds roughly
      0.5-1 s on `bureau tasks --quickfix`; the five-year projection is ~40 s
      serial for 400 open dossiers, and a cold cache pays that once. The
      optional commit-graph from `bureau init` helps by about 1.3x.
- [ ] `bureau tasks`: show "ready-to-close" dossiers. After `bureau seal` has been implemented, `bureau tasks` must check if there are any "open" dossiers that only contain "finished" tasks (i.e. `[x]` or `[-]`). For all such dossiers, print a warning after printing all found tasks. The goal is reminding the user to clean the output of `bureau tasks --all` by sealing ready-to-close dossiers.
- [ ] `bureau tasks`: warn about "stale dossiers", which means dossiers that haven't been sealed, still have non-finished tasks, and haven't been worked on in the last X days/weeks. This should provide a lot of value in the future if the user ends up having dozens of dossiers to remind them to take care of old non-finished work. Checking how long they haven't been worked on would depend on the last date they have in the `Worklog` section and compare it to their mtime. In fact, we could maybe extend this to also warn about dossiers that don't have any worklogs and which already are X days old, all to remind the user of working on them, but I'm slightly less sure about how to implement this.
- [ ] Maybe fix later: `bureau tasks` treats a task inside a fenced (or indented)
      code block as real work. `Tree::parse` only looks for a leading `-`, so an
      example checklist pasted into a dossier shows up in the listing. No
      current dossier has a fence, so this is latent; if it bites, track fence
      state and skip what is inside. The parser is deliberately looser than
      CommonMark, so this is a judgment call rather than a clear bug.

## report

- [ ] `bureau report` performance: mention (or write) a commit-graph. The
      path-limited history walk that finds each dossier's base commit costs
      ~1.2 µs per commit traversed, and `git commit-graph write --reachable`
      made the same query 2.4× faster (24.60 ms → 60.23 ms without it) on a
      20,000-commit repository with no code change at all. It is a repository
      setting rather than something bureau should do behind the user's back,
      so this is a README line, not a feature.
- [ ] `bureau report` diff size: a dossier created in the period diffs as its
      whole file, so `## Git diff` can dwarf the daily work that is the
      report's point. Consider a per-dossier `--numstat` line and a
      `--diff=full|stat|none` switch, or `--no-diff` plus `--stat`.
- [ ] `bureau report --brief`: one line per day, for a standup or a CV, with the
      full report left as the appendix. Also `--group dossier`, a dossier-major
      view that matches the diff half's order.
- [ ] `bureau report` workday view: weekends and holidays are ordinary quiet
      days, so a long period shows them as gaps. An opt-in `--workdays` or a
      small calendar file would let a report skip them without bureau guessing
      anyone's working week. Keep the full calendar as the default.
- [ ] `bureau report --filter`/`--menu`: a report about one dossier repeats that
      dossier's name three times -- once in the scope line under the title, once
      as the `###` heading in the daily work, once as the `###` heading in the
      diff half. With the scope line in place the two headings say nothing new,
      so the filtered report should drop them:

          # Report from 2025-10-05 to 2026-10-05

          Dossier: 9820 - mine crypto


          ## 2026-09-20 (Sunday)
          - bought a new gpu


          ## Git diff
          (No git changes were found)

      Losing the `###` headings also takes away the two blank lines that
      preceded them and the one that followed, so revisit the blank-line rule
      for a filtered report: with only `##` sections left, two empty lines
      between the scope line, each day and `## Git diff` may read as too much
      air. The `###` headings in the diff half are the same story from the
      other side: with the scope line naming the dossier, each diff block needs
      only its content, and the fold markers already delimit it.
- [ ] `bureau report`: an entry's own sections (`## Notes`, printed as
      `### Notes`) could be bold in a plain colour, to give the day's structure
      a little more contrast against the bullets under it. It is the same idea
      as the heading colours, one level down, and it stays redundant: the `###`
      already says it is a heading.
- [ ] `bureau report`: consider the same inside a diff block, where git paints
      the lines and the report deliberately passes them through untouched. Git's
      own slots can carry attributes, so `-c color.diff.old="bold red"`,
      `-c color.diff.new="bold green"` and `-c color.diff.context="bold white"`
      would bold the sections while keeping the red/green that a reader already
      knows -- no parsing of the diff, just three more pinned `-c` values, and
      `color.diff.context` is not pinned today at all, so a user's config can
      already colour it. Weigh it against the rule that the report never
      repaints a diff: white is a hue nothing else in the report uses, so the
      context lines would gain a colour the palette does not otherwise have.

## doctor

- [ ] `bureau doctor` follow-ups:
      - Warn on every broken link to a local file, in every note. Doctor
        checks inline links today; audit reference links and any other link
        form so no local target can go unchecked.
      - `--strict`, so warnings can fail a CI or pre-commit run.
      - An ignore/suppression mechanism, before the rule set grows further.
      - Revisit the missing `## Worked on Dossiers` warning: it is currently
        the largest source of noise, especially for entries that never mention
        a dossier.
      - Make ignored notes visible: non-date files in `entries/`, non-`.md`
        files in either notes directory, and any other file bureau will not
        read.
      - A narrow `--fix` for the mechanical repairs: line endings, missing
        worklog day links, and cross-link direction one.
      - Keep doctor out of task statistics, stale dossiers and sealing; those
        belong to `tasks`.
      - Share or parity-test the link/task rules with `tasks`, `worklog` and
        `report`, so doctor cannot drift from the commands.
      - Investigate how to deduplicate the common parser for linked dossiers
        across `worklog` and doctor.
      - Deferred checks: indentation warnings, empty plain bullets, missing
        non-required template sections, and anchors/reference links.

## seal

- [ ] `bureau seal <dossier>` — mark a dossier as sealed via a `sealed: <YYYY-MM-DD>`
      frontmatter field. Sealed dossiers should be excluded from `worklog` selection
      by default, with an `--all` flag to include them.
- [ ] Reading a note in full just to check whether it is sealed: `is_sealed` only
      looks at the leading frontmatter, but `source_of` reads the whole file.
      Reading just the head would save the I/O and the allocation on large
      dossiers; low value while notes are small, so it was left alone.

## rename

- [ ] `bureau rename`: for renaming dossiers and all relevant links, cause right now it'd need to be manually done. This would of course also commit the affected files

## init

- [x] `bureau init`: creates a Git repository if one is missing, asks for the
      author identity, writes `.gitattributes`, `.gitignore`, `.editorconfig`
      and an optional Neovim `.nvim.lua`, creates an optional welcome dossier,
      and applies the recommended local Git settings.
- [ ] VHS demo: add a checked-in `docs/demo.tape` and a way to regenerate the
      GIF, probably in a later branch once the build pipeline is settled. Use
      `bat` rather than `cat` if it makes the tutorial easier to read.
      - For the Neovim part, use a temporary `XDG_CONFIG_HOME/nvim/init.lua`
        with `vim.opt.exrc = true` and pre-trust `.nvim.lua`, so the trust
        prompt does not make the recording differ between runs.
- [ ] When the VHS/build pipeline exists, run `bureau doctor` (or the internal
      check it calls) against the generated welcome dossier and fail the job
      if that dossier reports any finding at all.
- [ ] README: add a section showing Neovim's automatic folds with a GIF, next
      to the general tutorial recording.
- [ ] Consider git hooks later; they are deliberately out of scope for the
      first `bureau init`.

## nvim

- [ ] `:Bureau!` fill-only variants for `tasks` and `doctor`. The commands
      currently fill and open the quickfix list. A bang would fill without
      opening, like `:grep` versus `:copen`, so a mapping or autocmd can
      refresh the list without a split stealing focus, and `:cnext`/`:copen`
      can open it later. It was left out because the initial workflow always
      wants the list visible.
- [ ] Version the generated `.nvim.lua` and let `bureau init` update an
      existing one: a marker/comment with the template version, plus an
      explicit refresh/diff so new commands reach existing repositories
      without overwriting user edits.

## Miscellaneous

- [ ] Rework the `README.md` to make it easier to understand to other people how `bureau` is meant to be used. Mention how the repo owner uses it with neovim+telescope, and how it should also work fine with vscode (ctrl-p toquickly switch between files, etc) and other code editors.
      - Mention too how the tool has been mostly vibecoded with Deepseek (because the implementation doesn't interest me thaaaat much in comparison to other personal projects, although it does a bit), but how at the same time it's meant for manual workflows
      - Make the small dependency footprint a selling point: five direct dependencies (anyhow, chrono, clap, dialoguer, sanitise-file-name) and 68 crates in `Cargo.lock`, so a cold `cargo build --release` takes seconds and `cargo install` is not a coffee break. The whole point is that a single self-contained binary drops into a notes repository without dragging a toolchain-sized dependency tree behind it.
      - The repo owner shall write the readme themselves and manually, so the LLM must simply help them brainstorm, structure the file and fix typos and wording issues
      - This tool should also work well enough with Obsidian, Joplin, ... right?
- [ ] Rework the documentation so it stops reading like pure AI slop. The
      subcommand pages restate themselves: the same rule shows up under Usage,
      Output and Checks, prose and tables say the same thing twice, and
      decisions nobody asked about get a paragraph of justification.
      `docs/subcommands/doctor.md` is the clearest example of the shape. Keep
      the facts -- command shapes, file formats, deliberate omissions -- and cut
      the rest: one example per idea, shorter sections, fewer tables. The repo
      owner should do the final pass by hand, like the README, with an LLM only
      helping with structure, typos and wording.
- [ ] Add a logo to the readme. I'm thinking of a drawer full of dossiers, maybe showing git-related. I wonder if I should really make it with AI due to ethical concerns, even if most of the code here has been written by deepseek.
- [ ] Shell completion for bash and fish
- [ ] Fix commit behavior. Whenever any `bureau` command is run, all files dependant on `bureau` (for now only entries/ and dossiers/) need to be committed. Need to discuss whether to create 1 commit per file, 1 commit per type of file (e.g. 1 commit for all daily entries, another for all dossiers). The problem to fix is that, after manually editing some files already created with `bureau new`, the changes aren't committed automatically, and then the user needs to do so manually, which is undesired.
- [ ] Automatic git squashing: squash automatically consecutive commits from
      the same day. This should make `git rev-parse` quite faster, because as
      far as I know, its time complexity scales linearly with the amount of
      commits it needs to traverse. A day is after all the time unit bureau
      works with.
- [ ] Let the user have their own custom templates for dossiers and entries.
