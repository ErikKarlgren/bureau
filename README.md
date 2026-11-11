# bureau
[![CI Badge](https://github.com/ErikKarlgren/bureau/actions/workflows/ci.yml/badge.svg)](https://github.com/ErikKarlgren/bureau/actions/workflows/ci.yml)

bureau keeps a traceable record of long investigations as plain Markdown in your git repository: one dossier per task or investigation, a daily entry, and a report that reconstructs any period from your notes and the commits.

- **Tracing, not just notes:** bureau commits every file it writes. `bureau report` then prints a Markdown report of your work for the chosen time period.
- **Your writing stays yours:** bureau creates the scaffolding, links files together and makes the git commits. It never writes your notes, because deciding what's important enough to write down is up to you.
- **Built for investigation work:** Create a dossier for each long debugging session, incident, non-trivial ticket (e.g. in legacy systems, migrations, low-level software, ...).
- **No lock-in:** Even if you uninstall bureau, you will still be able to read your notes.
- **One source of truth:** Your notes and the git history. No database, no sync service.
- **Small, fast and local:** 2.2 MB binary. No network, no account, no telemetry.

## Requirements
- `rustup` (only for installation and updates)
- `git`
- Linux or Windows (macOS should work, but not tested in CI)

## Installation
1. Install `rustup`, either [as the official docs say](https://rust-lang.org/tools/install/) or with your package manager.
2. Run the following command in a terminal:
    ```bash
    cargo install --locked --git https://github.com/ErikKarlgren/bureau
    ```
After a version bump, repeat step 2 every time you want to update bureau.

## Quick Start
Run the command below to create a repo for your notes. It will ask you several questions to help you set up your own repo. **If this is your first time, let it create a tutorial dossier** to get you started with bureau's commands and note-taking conventions.
```bash
mkdir ~/mybureau && cd ~/mybureau  # You can choose another directory for your notes if you prefer so
bureau init
```

This command is safe to be run again as many times as you want. It will only override the files and local git configurations you choose. This can be useful when updating to a new bureau version which introduces new or updated files.

After having set up your repo, you can create a daily entry for today by running:
```bash
bureau new entry
```

It will print the file name of today's entry afterwards. Run this command daily if you need to write notes that only make sense for a given day.

Then you can create a dossier by running:
```bash
bureau new dossier "Check bottomless pit"
```

It will prompt you for a description and an optional link to the ticket or issue.

You will spend most of your time working on dossiers. You can now get to write whatever you want with your editor inside the one we've just created: define tasks (and subtasks), add notes, add any necessary context you might need, etc. For reference, bureau works with the following format for tasks:
```md
- [ ] nothing done yet
- [.] ongoing (little progress made)
- [o] ongoing (a lot of progress made)
- [x] done
- [-] cancelled, won't do
- [?] blocked
```

bureau even supports having tasks nested below other ones *ad infinitum*, and you can mix them up with your notes:
```md
- [.] do daily routine
    - [x] greet your boss
        - I wonder if he's brought some chocolate to work today
    - [.] check the bottomless pit is, in fact, bottomless
        - [x] buy lantern
        - [?] go down
            - waiting for Tom to come
        - [ ] turn on lantern
```
This way, when you run the following command:
```bash
bureau tasks
```
You will see your tasks displayed like this:
```md
=== ACTIONABLE ===
# Check bottomless pit
- [.] do daily routine
    - [.] check the bottomless pit is, in fact, bottomless
        - [ ] turn on lantern

=== BLOCKED ===
# Check bottomless pit
- [.] do daily routine
    - [.] check the bottomless pit is, in fact, bottomless
        - [?] go down
```

After doing some work, you can log it for this dossier with:
```bash
bureau worklog
```

It will check what's the dossier with the most recent edits, show you a preview of the latest changes, and prompt you for a brief description (in the example above you could write "started daily routine"). Do this as often as you want, but preferably every time you finish a sizable amount of work. That description will be appended to the end of the dossier and a link to today's entry will be created.

Now you can make bureau print a Markdown report of today's changes with:
```bash
bureau report
```
Reports can be created for any given date, or even for a time period. Check `bureau report --help` for more options.

## License
MIT. See [LICENSE](LICENSE).

