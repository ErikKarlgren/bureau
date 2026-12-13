//! The command line interface.

use std::convert::Infallible;
use std::str::FromStr;

use clap::{Args, Parser, Subcommand};

/// Git-based work dossiers for legacy systems.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// What bureau can do.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a new dossier or entry.
    New {
        #[command(subcommand)]
        command: NewCommand,
    },
    /// Log a line of work against a dossier.
    Worklog(WorklogArgs),
    /// List the tasks in your dossiers and entries.
    Tasks(TasksArgs),
    /// Print a report of the work in a period.
    Report(ReportArgs),
    /// Set up a repository for bureau.
    Init,
    /// Check the notes for formatting problems.
    Doctor,
}

/// What `bureau new` can create.
#[derive(Debug, Subcommand)]
pub enum NewCommand {
    /// Create a new dossier and commit it.
    Dossier(DossierArgs),
    /// Create today's daily entry and commit it.
    Entry,
}

/// Arguments for `bureau new dossier`.
#[derive(Debug, Args)]
pub struct DossierArgs {
    /// Dossier name (no need to quote if it has spaces)
    #[arg(required = true, num_args = 1..)]
    pub name: Vec<String>,
}

/// Arguments for `bureau worklog`.
#[derive(Debug, Args)]
pub struct WorklogArgs {
    /// Part of a dossier's name to log against
    pub filter: Option<String>,

    /// Date to log against, in plain English or YYYY-MM-DD (defaults to today)
    #[arg(long, value_name = "DATE")]
    pub date: Option<String>,

    /// Choose a dossier from all of them instead of filtering
    #[arg(long, conflicts_with = "filter")]
    pub menu: bool,
}

/// Arguments for `bureau tasks`.
#[derive(Debug, Args)]
pub struct TasksArgs {
    /// List one dossier: the newest on its own, or the one matching PATTERN
    #[arg(
        long,
        value_name = "PATTERN",
        num_args = 0..=1,
        default_missing_value = ""
    )]
    pub filter: Option<Filter>,

    /// Choose a dossier from all of them instead of filtering
    #[arg(long, conflicts_with = "filter")]
    pub menu: bool,

    /// How wide the listing is: the default view, `--all` or `--stale`.
    #[command(flatten)]
    pub listing: ListingArgs,

    /// Print one `path:line:column:` location per task instead of the tree
    #[arg(long)]
    pub quickfix: bool,
}

/// The two ways to widen or narrow the task listing.
///
/// They are one struct so `TasksArgs` does not collect four unrelated booleans;
/// the flags themselves stay separate, and clap rejects them together.
#[derive(Debug, Args)]
pub struct ListingArgs {
    /// Also list finished and cancelled dossier tasks
    #[arg(long)]
    pub all: bool,

    /// Only list tasks untouched for 30 days or more
    #[arg(long, conflicts_with = "all")]
    pub stale: bool,
}

/// Arguments for `bureau report`.
#[derive(Debug, Args)]
pub struct ReportArgs {
    /// One day, in plain English or YYYY-MM-DD (defaults to today)
    #[arg(value_name = "DATE", conflicts_with_all = ["from", "to"])]
    pub date: Option<String>,

    /// First day of the period, inclusive (defaults to today)
    #[arg(long, value_name = "DATE")]
    pub from: Option<String>,

    /// Last day of the period, inclusive (defaults to today)
    #[arg(long, value_name = "DATE")]
    pub to: Option<String>,

    /// Leave out the git diff section
    #[arg(long)]
    pub no_diff: bool,

    /// Report one dossier whose name matches PATTERN
    #[arg(long, value_name = "PATTERN")]
    pub filter: Option<String>,

    /// Choose a dossier from all of them instead of filtering
    #[arg(long, conflicts_with = "filter")]
    pub menu: bool,
}

/// Which dossier `bureau tasks` is about, when `--filter` was given.
///
/// The flag has two meanings and the field is an `Option` because of it: no
/// `--filter` at all is `None`, `--filter` with nothing after it is
/// [`Filter::Newest`], and `--filter PATTERN` is [`Filter::Matching`]. An
/// `Option<Option<_>>` would say the same thing less clearly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// `--filter` on its own: the most recently modified dossier.
    Newest,
    /// `--filter PATTERN`: the dossier whose name matches it.
    Matching(String),
}

impl Filter {
    /// The pattern to match dossier names against, when there is one.
    #[must_use]
    pub const fn pattern(&self) -> Option<&str> {
        match self {
            Self::Matching(pattern) => Some(pattern.as_str()),
            Self::Newest => None,
        }
    }
}

impl FromStr for Filter {
    type Err = Infallible;

    /// The empty string is clap's "the flag was given with no value", which is
    /// what `default_missing_value` hands over; anything else is the pattern.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(if value.is_empty() {
            Self::Newest
        } else {
            Self::Matching(value.to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse arguments the way the process would, without a process.
    fn parse(arguments: &[&str]) -> Result<Cli, clap::Error> {
        let mut argv = vec!["bureau"];
        argv.extend_from_slice(arguments);
        Cli::try_parse_from(argv)
    }

    #[test]
    fn a_filter_and_a_menu_together_are_rejected() {
        // Both mean "pick a dossier"; letting one silently win is how
        // `--filter PATTERN --menu` and `--filter --menu` came to disagree.
        let cases: &[&[&str]] = &[
            &["tasks", "--filter", "auth", "--menu"],
            &["tasks", "--filter", "--menu"],
            &["worklog", "auth", "--menu"],
        ];

        for &arguments in cases {
            assert!(
                parse(arguments).is_err(),
                "{arguments:?} should be rejected"
            );
        }
    }

    #[test]
    fn doctor_takes_no_arguments() {
        assert!(parse(&["doctor"]).is_ok());
        assert!(parse(&["doctor", "extra"]).is_err());
    }

    #[test]
    fn init_takes_no_arguments() {
        assert!(parse(&["init"]).is_ok());
        assert!(parse(&["init", "extra"]).is_err());
    }

    #[test]
    fn each_way_of_choosing_is_accepted_on_its_own() {
        let cases: &[&[&str]] = &[
            &["tasks", "--filter", "auth"],
            &["tasks", "--filter"],
            &["tasks", "--menu"],
            &["worklog", "auth"],
            &["worklog", "--menu"],
        ];

        for &arguments in cases {
            assert!(parse(arguments).is_ok(), "{arguments:?} should be accepted");
        }
    }

    #[test]
    fn tasks_accepts_quickfix_with_every_selection() {
        let cases: &[&[&str]] = &[
            &["tasks", "--quickfix"],
            &["tasks", "--quickfix", "--all"],
            &["tasks", "--quickfix", "--filter", "auth"],
            &["tasks", "--quickfix", "--filter"],
            &["tasks", "--quickfix", "--menu"],
        ];

        for &arguments in cases {
            assert!(parse(arguments).is_ok(), "{arguments:?} should be accepted");
        }
    }

    #[test]
    fn stale_is_a_narrower_view_than_all() {
        assert!(parse(&["tasks", "--stale"]).is_ok());
        assert!(parse(&["tasks", "--stale", "--quickfix"]).is_ok());
        assert!(parse(&["tasks", "--stale", "--filter", "auth"]).is_ok());
        assert!(parse(&["tasks", "--stale", "--menu"]).is_ok());

        // `--all` widens the listing; `--stale` narrows it. Letting one win
        // silently is how the two meanings would drift apart.
        assert!(parse(&["tasks", "--stale", "--all"]).is_err());
    }
}
