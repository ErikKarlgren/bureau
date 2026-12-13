//! The text handling behind `bureau tasks`.
//!
//! Everything here is a pure function over strings, so the fiddly parts --
//! how a bullet is read, what nests under what, and which nodes a section
//! keeps -- are tested without touching the filesystem.
//!
//! A file is first split into an [`Outline`] at its ATX headings, because a
//! heading is a hard section boundary. Within each section, one rule decides
//! every state: *print every node that matches the section's predicate, and
//! every ancestor of a match*. That is why rendering is a single filtered walk
//! down the tree rather than three renderers.

use std::fmt;

use chrono::NaiveDate;

use crate::fence::Fence;
use crate::heading;
use crate::style::Palette;

/// How many spaces one level of nesting is in the *output*.
///
/// Nothing in the input is measured in levels: how deep a bullet sits is
/// decided by comparing its indentation with the bullets above it, so a file
/// indented by two spaces, four, or eight nests the same way.
const LEVEL: usize = 2;

/// How far a tab advances when indentation is being compared.
const TAB: usize = 4;

/// How many days a task must go untouched before it is stale.
pub const STALE_DAYS: u32 = 30;

/// The marker that turns a bullet into a task, and what it means.
///
/// A bullet whose text does not start with one of these is not a task: it may
/// still be printed as the ancestor of one, but it never matches a section on
/// its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Todo,
    Doing,
    Almost,
    Waiting,
    Done,
    Cancelled,
}

impl State {
    /// The state a single marker character stands for, `None` when no marker
    /// does.
    #[must_use]
    pub const fn from_symbol(symbol: char) -> Option<Self> {
        match symbol {
            ' ' => Some(Self::Todo),
            '.' => Some(Self::Doing),
            'o' => Some(Self::Almost),
            '?' => Some(Self::Waiting),
            'x' => Some(Self::Done),
            '-' => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// The character this state is written with.
    #[must_use]
    pub const fn symbol(self) -> char {
        match self {
            Self::Todo => ' ',
            Self::Doing => '.',
            Self::Almost => 'o',
            Self::Waiting => '?',
            Self::Done => 'x',
            Self::Cancelled => '-',
        }
    }

    /// Whether the work is still outstanding.
    ///
    /// `Waiting` is open even though it is also blocked: there is something to
    /// do, it just cannot be done yet. Keeping it open is what stops a
    /// finished task above it from counting as finished itself.
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(
            self,
            Self::Todo | Self::Doing | Self::Almost | Self::Waiting
        )
    }

    /// Whether the work is over with.
    #[must_use]
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

/// One bullet, and the ones nested under it.
#[derive(Debug, Clone)]
pub struct Node {
    /// The marker, or `None` for a bullet that is only prose.
    pub marker: Option<State>,
    /// The list marker as written: `-`, `1.` or `12)`.
    ///
    /// It is kept verbatim so a numbered task prints with the number it was
    /// written with, gaps and all, rather than being renumbered.
    pub prefix: String,
    /// The bullet's text, with the list marker and task marker removed.
    pub text: String,
    /// The 1-based line the bullet was read from.
    pub line: usize,
    /// The 1-based byte column of the bullet's list marker.
    ///
    /// This is a byte column, not the tab-expanded width nesting uses: a tab
    /// counts as its one byte, which is what an editor's `%c` expects.
    pub column: usize,
    /// The parent's index, `None` at the top level.
    pub parent: Option<usize>,
    /// The indices of the bullets nested directly under this one.
    pub children: Vec<usize>,
}

/// A whole file: every bullet, in document order, as one or more trees.
#[derive(Debug, Default)]
pub struct Tree {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

/// What a section asks of the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Actionable,
    Blocked,
    Finished,
}

/// How much of a section prints.
///
/// `Actions` is what a plain run asks for: only the work there is something to
/// do about right now, which is the tasks to pick up and the waits to chase.
/// `All`, which `--all` selects, also prints the work there is nothing to do
/// about: finished tasks, and the tasks a wait is holding up. `Stale`, which
/// `--stale` selects, asks the same widened `BLOCKED` question but keeps only
/// stale tasks and never prints `FINISHED`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Actions,
    All,
    Stale,
}

/// The kind of note a task came from.
///
/// Only a couple of display rules differ between a daily entry and a dossier,
/// but they are the rules that decide whether a template heading is noise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Entry,
    Dossier,
}

impl SourceKind {
    /// Whether a note of this kind has anything for `section`.
    ///
    /// `FINISHED` is the dossier's section: a finished task in a daily entry
    /// has served its purpose, so entries appear in `ACTIONABLE` and `BLOCKED`
    /// and nowhere else.
    #[must_use]
    pub const fn shows(self, section: Section) -> bool {
        !matches!((self, section), (Self::Entry, Section::Finished))
    }
}

/// One task location the quickfix view prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    /// The 1-based line in the note the task was read from.
    pub line: usize,
    /// The 1-based byte column of the bullet's list marker.
    pub column: usize,
    /// The task as the listing prints it, without indentation.
    pub text: String,
    /// The task's stale age in days, when it is old enough to be stale.
    pub age: Option<u32>,
}

/// Where the dates a note's lines were last touched come from.
///
/// A dossier's dates come from `git blame`; an entry's come from its date, so
/// every line in the entry has the same one. Keeping the two in one enum lets
/// the age and marker rules stay one pure pass over the tree.
#[derive(Debug, Clone, Copy)]
pub enum Ages<'a> {
    /// One date per line, indexed by the line number minus one.
    Lines(&'a [Option<NaiveDate>]),
    /// The same date for every line.
    Uniform(NaiveDate),
}

impl Ages<'_> {
    /// The date a 1-based line was last touched, when it is known.
    fn date_at(self, line: usize) -> Option<NaiveDate> {
        match self {
            Self::Lines(dates) => line
                .checked_sub(1)
                .and_then(|index| dates.get(index).copied().flatten()),
            Self::Uniform(date) => Some(date),
        }
    }
}

/// How a run knows which tasks are stale.
///
/// `ages` says what touched each line, `today` supplies the calendar, and
/// `threshold` is the number of days after which an open task is stale.
/// `only` turns the markers on or off: the plain listing shows the markers but
/// keeps every task, and the `--stale` view keeps only the stale matches.
#[derive(Debug, Clone, Copy)]
pub struct Stale<'a> {
    /// Where each line's date comes from.
    pub ages: Ages<'a>,
    /// The day the run is about.
    pub today: NaiveDate,
    /// How many days a task must go untouched to be stale.
    pub threshold: u32,
    /// Whether only stale tasks are matches.
    pub only: bool,
}

impl Stale<'_> {
    /// The age in whole days of a 1-based line, when its date is known.
    fn age_at(self, line: usize) -> Option<u32> {
        let date = self.ages.date_at(line)?;
        Some(days_between(self.today, date))
    }
}

/// The age of every task in one note that is stale, and the oldest of them.
///
/// A dossier with no stale task has `count == 0` and `oldest == None`; the
/// command uses this to sort dossiers in the stale view without rendering them
/// twice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StaleStats {
    /// The oldest stale task's age in days.
    pub oldest: Option<u32>,
    /// How many tasks in the note are stale.
    pub count: usize,
}

impl Scope {
    /// The sections a run prints, in the order they print.
    #[must_use]
    pub const fn sections(self) -> &'static [Section] {
        match self {
            Self::Actions | Self::Stale => &[Section::Actionable, Section::Blocked],
            Self::All => &[Section::Actionable, Section::Blocked, Section::Finished],
        }
    }
}

/// The section-level settings one render walk carries down the tree.
struct RenderPass<'a> {
    section: Section,
    scope: Scope,
    palette: Palette,
    stale: Option<&'a StaleFilter<'a>>,
}

/// The per-node ages one render pass works from.
///
/// `Stale` says where the dates come from; this is what that becomes once the
/// tree has folded each subtree's newest bullet into a per-node age. `only` is
/// the difference between showing the markers on every task and keeping only
/// the stale matches.
struct StaleFilter<'a> {
    ages: &'a [Option<u32>],
    threshold: u32,
    only: bool,
}

impl StaleFilter<'_> {
    /// The tree age of `node`, when every path to it had a date.
    fn age(&self, node: usize) -> Option<u32> {
        self.ages.get(node).copied().flatten()
    }

    /// The age to print on `node`, when the task is stale and open.
    ///
    /// A finished task is never stale: the marker is about work that is still
    /// outstanding, and `--all` prints closed work without one.
    fn marker_age(&self, tree: &Tree, node: usize) -> Option<u32> {
        if !tree.is_open(node) {
            return None;
        }

        let age = self.age(node)?;
        (age >= self.threshold).then_some(age)
    }

    /// Whether `node` itself is the subject of a stale run.
    fn is_stale(&self, tree: &Tree, node: usize) -> bool {
        self.marker_age(tree, node).is_some()
    }
}

impl Section {
    /// The heading a section prints under.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Actionable => "ACTIONABLE",
            Self::Blocked => "BLOCKED",
            Self::Finished => "FINISHED",
        }
    }

    /// Whether the section is about this node, rather than about something
    /// below it.
    ///
    /// Only a task is ever the subject of a section: a bullet with no marker
    /// matches nothing, whatever sits above it, and neither does a finished
    /// task in `ACTIONABLE` or `BLOCKED`, where a `[?]` above it would otherwise
    /// drag it in. Either way it can still print as the ancestor of a task
    /// that does match.
    ///
    /// `BLOCKED` is the one section whose width depends on the scope: a plain
    /// run is about the waits themselves, and `--all` is about everything they
    /// hold up as well. `--stale` asks the same widened question, so a stale
    /// task under a wait is a match too.
    fn matches(
        self,
        tree: &Tree,
        node: usize,
        scope: Scope,
        stale: Option<&StaleFilter<'_>>,
    ) -> bool {
        if stale.is_some_and(|filter| filter.only && !filter.is_stale(tree, node)) {
            return false;
        }

        if !tree.is_task(node) || (self != Self::Finished && tree.is_finished(node)) {
            return false;
        }

        match self {
            // Work that can be picked up now: open, and not waiting on
            // anything above it. A `[?]` task is open but is exactly what its
            // own section is for, so it is not also a pending one.
            Self::Actionable => tree.is_open(node) && !tree.is_blocked(node),
            // The waits themselves, or -- once `--all` or `--stale` asks for
            // it -- the whole branch each one is holding up.
            Self::Blocked => match scope {
                Scope::Actions => tree.is_waiting(node),
                Scope::All | Scope::Stale => tree.is_blocked(node),
            },
            // `is_finished` alone would print a `[x]` that still has work
            // below it. The section claims the work is over, so a node with
            // anything unfinished underneath does not belong in it.
            Self::Finished => tree.is_finished(node) && !tree.any_open_descendant(node),
        }
    }
}

impl fmt::Display for Section {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.heading())
    }
}

impl Tree {
    /// Read every bullet in `content` into a tree.
    ///
    /// Non-bullet lines are ignored, including `##` headings, so the same
    /// rules work in a dossier and in a daily entry with no section
    /// convention to maintain. A fenced code block is skipped whole: its
    /// bullets are examples, not work.
    #[must_use]
    pub fn parse(content: &str) -> Self {
        Self::parse_at(content, 1)
    }

    /// Read every bullet in `content`, whose first line is line `first`.
    ///
    /// `Outline::parse` splits a note at its headings and parses each block on
    /// its own, so a block has to know the file line it starts at.
    fn parse_at(content: &str, first: usize) -> Self {
        let mut tree = Self::default();
        // The ancestors a following bullet could still nest into, outermost
        // first, each with the indentation that opened it. Their indentation
        // strictly increases, which is what makes "deeper than the one before
        // it" the only way to nest.
        let mut open: Vec<(usize, usize)> = Vec::new();
        let mut fence: Option<Fence> = None;

        for (offset, line) in content.lines().enumerate() {
            let number = first.saturating_add(offset);

            if let Some(open_fence) = fence {
                if open_fence.closes(line) {
                    fence = None;
                }
                continue;
            }

            if let Some(open_fence) = Fence::opening(line) {
                fence = Some(open_fence);
                continue;
            }

            let Some((bullet, indent)) = parse_line(line) else {
                continue;
            };

            // A bullet nests into the nearest bullet indented less than it is.
            // One indented *the same* as an earlier bullet is its sibling, and
            // closes it and everything deeper off -- which is what keeps a
            // list where several bullets share a deeper indentation flat
            // instead of staircasing them.
            open.retain(|(opened, _)| *opened < indent);
            let parent = open.last().map(|(_, node)| *node);

            let node = tree.push(bullet, parent, number);

            match parent {
                Some(parent) => tree.attach(parent, node),
                None => tree.roots.push(node),
            }

            open.push((indent, node));
        }

        tree
    }

    /// Add a node, returning its index.
    fn push(&mut self, bullet: Bullet, parent: Option<usize>, line: usize) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Node {
            marker: bullet.marker,
            prefix: bullet.prefix,
            text: bullet.text,
            line,
            column: bullet.column,
            parent,
            children: Vec::new(),
        });
        index
    }

    /// File a bullet under the one it nests into.
    fn attach(&mut self, parent: usize, node: usize) {
        if let Some(parent) = self.nodes.get_mut(parent) {
            parent.children.push(node);
        }
    }

    /// A node's marker.
    #[must_use]
    pub fn marker(&self, node: usize) -> Option<State> {
        self.nodes.get(node)?.marker
    }

    /// Whether the node is a task at all.
    fn is_task(&self, node: usize) -> bool {
        self.marker(node).is_some()
    }

    /// Whether the node is a task, and open.
    fn is_open(&self, node: usize) -> bool {
        self.marker(node).is_some_and(State::is_open)
    }

    /// Whether the node is a task, and over with.
    fn is_finished(&self, node: usize) -> bool {
        self.marker(node).is_some_and(State::is_finished)
    }

    /// Whether the node has any open task anywhere below it.
    fn any_open_descendant(&self, node: usize) -> bool {
        let mut stack: Vec<usize> = self
            .nodes
            .get(node)
            .map(|node| node.children.clone())
            .unwrap_or_default();

        while let Some(index) = stack.pop() {
            let Some(descendant) = self.nodes.get(index) else {
                continue;
            };

            if descendant.marker.is_some_and(State::is_open) {
                return true;
            }

            stack.extend(descendant.children.iter().copied());
        }

        false
    }

    /// Whether the node's own marker is the one that waits.
    fn is_waiting(&self, node: usize) -> bool {
        self.marker(node) == Some(State::Waiting)
    }

    /// Whether the node is a task on wait, or sits anywhere under one.
    fn is_blocked(&self, node: usize) -> bool {
        // Starting at the node itself, so a `[?]` task is blocked for its own
        // sake and not only for the sake of what is below it.
        let mut current = Some(node);

        while let Some(index) = current {
            let Some(candidate) = self.nodes.get(index) else {
                return false;
            };

            if self.is_waiting(index) {
                return true;
            }

            current = candidate.parent;
        }

        false
    }

    /// Whether anything in the tree is still open.
    ///
    /// A dossier with nothing open has no stale work to mark, so the command
    /// does not have to ask git about it at all.
    #[must_use]
    pub fn has_open(&self) -> bool {
        self.nodes
            .iter()
            .any(|node| node.marker.is_some_and(State::is_open))
    }

    /// The age of every node, folding each subtree's newest bullet into it.
    ///
    /// Nodes are visited in reverse document order so every child is answered
    /// before its parent; a parent is as new as the newest bullet anywhere
    /// below it, which is what makes work on a child count as work on the task
    /// that holds it. Bullets with no marker participate too: an annotation
    /// added under a task is work on that task.
    fn node_ages(&self, stale: Stale<'_>) -> Vec<Option<u32>> {
        let mut ages: Vec<Option<u32>> = vec![None; self.nodes.len()];

        for (index, node) in self.nodes.iter().enumerate().rev() {
            let newest_child = node
                .children
                .iter()
                .filter_map(|child| ages.get(*child).copied().flatten())
                .min();
            let age = match (stale.age_at(node.line), newest_child) {
                (Some(own), Some(child)) => Some(own.min(child)),
                (own, child) => own.or(child),
            };

            if let Some(slot) = ages.get_mut(index) {
                *slot = age;
            }
        }

        ages
    }

    /// The stale tasks in this tree, and the oldest of them.
    ///
    /// Finished tasks are not stale: the marker is about outstanding work, so
    /// only open tasks count, whatever their age.
    #[must_use]
    pub fn stale_stats(&self, stale: Stale<'_>) -> StaleStats {
        let ages = self.node_ages(stale);
        let mut stats = StaleStats::default();

        for (index, node) in self.nodes.iter().enumerate() {
            if !node.marker.is_some_and(State::is_open) {
                continue;
            }

            let Some(age) = ages.get(index).copied().flatten() else {
                continue;
            };
            if age < stale.threshold {
                continue;
            }

            stats.count = stats.count.saturating_add(1);
            stats.oldest = Some(stats.oldest.map_or(age, |oldest| oldest.max(age)));
        }

        stats
    }

    /// The held-up count to print on a wait, when its work is hidden.
    ///
    /// Only the default `Actions` view hides a wait's subtree; `--all` prints
    /// it, and `--stale` is about a different question. A wait with nothing
    /// open below it has nothing to announce.
    fn held_up_marker(
        &self,
        node: usize,
        scope: Scope,
        stale: Option<&StaleFilter<'_>>,
    ) -> Option<usize> {
        if self.marker(node) != Some(State::Waiting)
            || scope != Scope::Actions
            || stale.is_some_and(|filter| filter.only)
        {
            return None;
        }

        let count = self.open_descendants(node);
        (count > 0).then_some(count)
    }

    /// How many unfinished tasks sit anywhere below `node`.
    ///
    /// This is what a wait is holding up when its subtree is hidden by the
    /// default view: open tasks only, and the wait itself is not one of them.
    fn open_descendants(&self, node: usize) -> usize {
        let mut count = 0usize;
        let mut stack: Vec<usize> = self
            .nodes
            .get(node)
            .map(|node| node.children.clone())
            .unwrap_or_default();

        while let Some(index) = stack.pop() {
            let Some(descendant) = self.nodes.get(index) else {
                continue;
            };

            if descendant.marker.is_some_and(State::is_open) {
                count = count.saturating_add(1);
            }

            stack.extend(descendant.children.iter().copied());
        }

        count
    }
}

impl Tree {
    /// The lines one section of this tree prints, at two spaces per level.
    ///
    /// A node prints when it belongs to the section, or when a node below it
    /// does and it is on the way there. Nothing else prints: no sibling, no
    /// closed task, and no bullet that is not a link in such a chain. The
    /// scope is what decides how wide `BLOCKED` reaches, and the palette what
    /// each line is drawn in.
    #[must_use]
    #[cfg(test)]
    pub fn render(&self, section: Section, scope: Scope, palette: Palette) -> Vec<String> {
        self.render_with(section, scope, palette, None)
    }

    /// [`Self::render`] with line ages, so stale tasks can carry their marker.
    ///
    /// `stale` is `Some` for every run that knows a note's line dates, whether
    /// or not it is a `--stale` run: the marker is part of the normal listing
    /// too. When `stale.only` is set, only stale tasks match; otherwise the
    /// ages only annotate.
    #[must_use]
    pub fn render_with(
        &self,
        section: Section,
        scope: Scope,
        palette: Palette,
        stale: Option<Stale<'_>>,
    ) -> Vec<String> {
        let ages = stale.map(|stale| self.node_ages(stale));
        let filter = stale.and_then(|stale| {
            ages.as_deref().map(|ages| StaleFilter {
                ages,
                threshold: stale.threshold,
                only: stale.only,
            })
        });

        let pass = RenderPass {
            section,
            scope,
            palette,
            stale: filter.as_ref(),
        };
        let mut lines = Vec::new();

        for root in &self.roots {
            self.render_node(*root, 0, &pass, &mut lines);
        }

        lines
    }

    /// The lines a whole file prints: every bullet, at two spaces per level.
    ///
    /// Nothing is filtered, no section is consulted and nothing is painted,
    /// which is what `bureau report` needs to print a day's notes as they were
    /// written: the report's colour marks its structure, not task state.
    #[must_use]
    pub fn render_all(&self) -> Vec<String> {
        let mut lines = Vec::new();

        for root in &self.roots {
            self.render_all_node(*root, 0, &mut lines);
        }

        lines
    }

    /// Every node that belongs to `section`, in document order, with its ages.
    ///
    /// Unlike [`Self::render`], this keeps no ancestors: a line is a location
    /// only when the section is about that task itself.
    fn positions_with(
        &self,
        section: Section,
        scope: Scope,
        stale: Option<Stale<'_>>,
    ) -> Vec<Position> {
        let ages = stale.map(|stale| self.node_ages(stale));
        let filter = stale.and_then(|stale| {
            ages.as_deref().map(|ages| StaleFilter {
                ages,
                threshold: stale.threshold,
                only: stale.only,
            })
        });

        let mut positions = Vec::new();

        for root in &self.roots {
            self.collect_positions(*root, section, scope, filter.as_ref(), &mut positions);
        }

        positions
    }

    /// Collect the matches under `node`, skipping a subtree the section would
    /// not walk into.
    ///
    /// `leads_to_a_match` is the same gate the renderer uses, so the quickfix
    /// view cannot list a task the listing does not print: a closed subtree
    /// under a closed task with open work is skipped whole, and so is
    /// everything under a wait without `--all`.
    fn collect_positions(
        &self,
        node: usize,
        section: Section,
        scope: Scope,
        stale: Option<&StaleFilter<'_>>,
        positions: &mut Vec<Position>,
    ) {
        if !self.leads_to_a_match(node, section, scope, stale) {
            return;
        }

        let Some(current) = self.nodes.get(node) else {
            return;
        };

        if section.matches(self, node, scope, stale) {
            let age = stale.and_then(|filter| filter.marker_age(self, node));
            let held_up = self.held_up_marker(node, scope, stale);
            positions.push(Position {
                line: current.line,
                column: current.column,
                text: annotated_plain_bullet(current, age, held_up),
                age,
            });
        }

        for child in &current.children {
            self.collect_positions(*child, section, scope, stale, positions);
        }
    }

    /// Print one node and everything under it, in document order.
    fn render_all_node(&self, node: usize, depth: usize, lines: &mut Vec<String>) {
        let Some(current) = self.nodes.get(node) else {
            return;
        };

        lines.push(indent(&plain_bullet(current), depth));

        for child in &current.children {
            self.render_all_node(*child, depth.saturating_add(1), lines);
        }
    }

    /// Print one node and whatever below it belongs to `section`.
    ///
    /// A node prints when it belongs to the section, or when it is on the way
    /// down to a node that does.
    fn render_node(
        &self,
        node: usize,
        depth: usize,
        pass: &RenderPass<'_>,
        lines: &mut Vec<String>,
    ) {
        let Some(current) = self.nodes.get(node) else {
            return;
        };

        if !self.leads_to_a_match(node, pass.section, pass.scope, pass.stale) {
            return;
        }

        // Whatever the children print goes under this line, so note where
        // they start and put this line in front of them once they are done.
        let first = lines.len();
        for child in &current.children {
            self.render_node(*child, depth.saturating_add(1), pass, lines);
        }
        let age = pass.stale.and_then(|filter| filter.marker_age(self, node));
        let held_up = self.held_up_marker(node, pass.scope, pass.stale);
        lines.insert(
            first,
            indent(
                &render_bullet(current, pass.section, pass.palette, age, held_up),
                depth,
            ),
        );
    }

    /// Whether `node` prints in `section`: either it belongs there, or it is
    /// an ancestor of something that does.
    ///
    /// A closed task is the context for work that `section` prints under it --
    /// the `- [x] Create tests` whose last subtask is still open -- and for
    /// nothing else. It is not the context for a closed task, so a closed
    /// subtree with no open work in it is left out rather than listed under
    /// another heading, and it is not the context for a section that walks
    /// through closed tasks only, which is `FINISHED` itself.
    ///
    /// What counts as "work the section prints" is the section's own predicate
    /// and not merely an open marker: a wait under a closed task belongs in
    /// `BLOCKED`, not in `ACTIONABLE`, and open work under one belongs in
    /// `ACTIONABLE`, not in `BLOCKED`.
    fn leads_to_a_match(
        &self,
        node: usize,
        section: Section,
        scope: Scope,
        stale: Option<&StaleFilter<'_>>,
    ) -> bool {
        if section.matches(self, node, scope, stale) {
            return true;
        }

        // Nothing under a block can be pending, so a pending listing does not
        // walk into one and does not print the chain above it either.
        if section == Section::Actionable && self.is_blocked(node) {
            return false;
        }

        if self.is_finished(node) && section == Section::Finished {
            return false;
        }

        let Some(current) = self.nodes.get(node) else {
            return false;
        };

        current
            .children
            .iter()
            .any(|child| self.leads_to_a_match(*child, section, scope, stale))
    }
}

/// A document's task bullets, grouped by the headings above them.
///
/// A heading is a hard section boundary: a bullet after it starts a new tree,
/// however deeply it is indented. That is what lets the heading be printed
/// without cutting through a task tree, and it is how `bureau report` already
/// treats an entry's sections.
#[derive(Debug, Default)]
pub struct Outline {
    headings: Vec<Heading>,
    blocks: Vec<Block>,
}

/// One heading line, kept as written so the listing can print it verbatim.
#[derive(Debug)]
struct Heading {
    /// The ATX level, which decides whether the heading may be hidden.
    level: usize,
    line: String,
    text: String,
}

/// The bullets between one heading and the next.
#[derive(Debug)]
struct Block {
    /// The headings this block sits under, outermost first.
    path: Vec<usize>,
    tree: Tree,
}

/// The heading names hidden when they are the only outermost group in a
/// source and section.
///
/// `None` in the first column means every source kind. The table is kept
/// explicit so adding or removing a case is one line, and the names live in
/// constants rather than inside a predicate. Only `##` headings are candidates;
/// a deeper heading is always kept.
const PENDING: &str = "Pending";
const COMPLETED: &str = "Completed";
const NOTES: &str = "Notes";
const HIDDEN_LEVEL: usize = 2;

const HIDDEN_WHEN_ALONE: &[(Option<SourceKind>, Section, &str)] = &[
    (None, Section::Actionable, PENDING),
    (None, Section::Blocked, PENDING),
    (None, Section::Finished, COMPLETED),
    (Some(SourceKind::Entry), Section::Actionable, NOTES),
    (Some(SourceKind::Entry), Section::Blocked, NOTES),
];

/// Whether `heading` is one of the names this source and section hides when it
/// is the only group left.
fn hidden_when_alone(kind: SourceKind, section: Section, heading: &str) -> bool {
    HIDDEN_WHEN_ALONE
        .iter()
        .any(|&(source, hidden_section, name)| {
            let applies_to_kind = source.is_none_or(|source| source == kind);

            applies_to_kind && hidden_section == section && heading.eq_ignore_ascii_case(name)
        })
}

impl Outline {
    /// Read every heading and bullet in `content`.
    ///
    /// A level-1 heading is the file's own title and is ignored: the source
    /// heading already names the file. Every deeper heading starts a section,
    /// and bullets before the first one belong to the source as a whole.
    #[must_use]
    pub fn parse(content: &str) -> Self {
        let mut outline = Self::default();
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut path: Vec<usize> = Vec::new();
        let mut body = String::new();
        let mut body_line = 1usize;

        for (index, line) in content.split_inclusive('\n').enumerate() {
            let number = index.saturating_add(1);

            let Some((level, text)) = heading::parse(line) else {
                if body.is_empty() {
                    body_line = number;
                }
                body.push_str(line);
                continue;
            };

            outline.push_block(&mut body, &path, body_line);

            if level == 1 {
                stack.clear();
                path.clear();
                continue;
            }

            stack.retain(|(opened, _)| *opened < level);
            let index = outline.headings.len();
            outline.headings.push(Heading {
                level,
                line: line.trim_end_matches(['\r', '\n']).to_owned(),
                text: text.to_owned(),
            });
            stack.push((level, index));
            path = stack.iter().map(|(_, index)| *index).collect();
        }

        outline.push_block(&mut body, &path, body_line);
        outline
    }

    /// File the accumulated body under `path`, dropping an empty one.
    fn push_block(&mut self, body: &mut String, path: &[usize], first_line: usize) {
        if body.trim().is_empty() {
            body.clear();
            return;
        }

        let tree = Tree::parse_at(body, first_line);
        body.clear();
        self.blocks.push(Block {
            path: path.to_vec(),
            tree,
        });
    }

    /// Whether any block in the note has an open task.
    ///
    /// A note whose work is all finished has no stale task and no marker to
    /// draw, so the command can leave git alone for it.
    #[must_use]
    pub fn has_open(&self) -> bool {
        self.blocks.iter().any(|block| block.tree.has_open())
    }

    /// The stale tasks in the note, and the oldest of them.
    #[must_use]
    pub fn stale_stats(&self, stale: Stale<'_>) -> StaleStats {
        let mut stats = StaleStats::default();

        for block in &self.blocks {
            let block = block.tree.stale_stats(stale);
            stats.count = stats.count.saturating_add(block.count);
            stats.oldest = match (stats.oldest, block.oldest) {
                (Some(left), Some(right)) => Some(left.max(right)),
                (left, right) => left.or(right),
            };
        }

        stats
    }

    /// Every task in `section`, in document order, as a quickfix location.
    ///
    /// Only the tasks that belong to the section are returned: the ancestors
    /// that give the listing its shape are context, not jump targets. Entries
    /// have no `FINISHED` tasks; see [`SourceKind::shows`].
    #[must_use]
    #[cfg(test)]
    pub fn positions(&self, kind: SourceKind, section: Section, scope: Scope) -> Vec<Position> {
        self.positions_with(kind, section, scope, None)
    }

    /// [`Self::positions`] with line ages, so locations can carry a marker.
    #[must_use]
    pub fn positions_with(
        &self,
        kind: SourceKind,
        section: Section,
        scope: Scope,
        stale: Option<Stale<'_>>,
    ) -> Vec<Position> {
        if !kind.shows(section) {
            return Vec::new();
        }

        let mut positions = Vec::new();
        for block in &self.blocks {
            positions.extend(block.tree.positions_with(section, scope, stale));
        }
        positions
    }

    /// The lines this outline prints for `section`, headings included.
    ///
    /// Headings are kept only when they lead to something printed in this
    /// section, so a section that holds no task under `## foo` never mentions
    /// `foo`. A heading that only repeats the section's own name is left out
    /// when it is the sole outermost group; see [`HIDDEN_WHEN_ALONE`].
    #[must_use]
    #[cfg(test)]
    pub fn render(
        &self,
        kind: SourceKind,
        section: Section,
        scope: Scope,
        palette: Palette,
    ) -> Vec<String> {
        self.render_with(kind, section, scope, palette, None)
    }

    /// [`Self::render`] with line ages, so stale tasks can carry their marker.
    #[must_use]
    pub fn render_with(
        &self,
        kind: SourceKind,
        section: Section,
        scope: Scope,
        palette: Palette,
        stale: Option<Stale<'_>>,
    ) -> Vec<String> {
        let mut rendered: Vec<(&[usize], Vec<String>)> = Vec::new();

        for block in &self.blocks {
            let lines = block.tree.render_with(section, scope, palette, stale);
            if !lines.is_empty() {
                rendered.push((block.path.as_slice(), lines));
            }
        }

        if rendered.is_empty() {
            return Vec::new();
        }

        let mut outermost: Vec<usize> = Vec::new();
        let mut headingless = false;

        for (path, _) in &rendered {
            match path.first() {
                Some(index) => {
                    if !outermost.contains(index) {
                        outermost.push(*index);
                    }
                }
                None => headingless = true,
            }
        }

        let hidden = match (headingless, outermost.as_slice()) {
            (false, [index]) => self
                .headings
                .get(*index)
                .filter(|heading| {
                    heading.level == HIDDEN_LEVEL && hidden_when_alone(kind, section, &heading.text)
                })
                .map(|_| *index),
            _ => None,
        };

        let mut lines = Vec::new();
        let mut shown: Vec<usize> = Vec::new();

        for (path, tasks) in rendered {
            let display: Vec<usize> = path
                .iter()
                .copied()
                .filter(|index| Some(*index) != hidden)
                .collect();
            let common = shown
                .iter()
                .zip(display.iter())
                .take_while(|(left, right)| left == right)
                .count();
            shown.truncate(common);

            for index in display.iter().skip(common) {
                if let Some(heading) = self.headings.get(*index) {
                    lines.push(heading.line.clone());
                }
                shown.push(*index);
            }

            lines.extend(tasks);
        }

        lines
    }
}

/// One bullet's marker, text and position, as read off a line.
#[derive(Debug)]
struct Bullet {
    marker: Option<State>,
    prefix: String,
    text: String,
    /// The 1-based byte column of the bullet's first list-marker character.
    column: usize,
}

/// The bullet a line is, and how far it is indented, or `None` when the line
/// is not a bullet at all.
fn parse_line(line: &str) -> Option<(Bullet, usize)> {
    let (indent, rest) = split_indent(line);
    let (prefix, tail) = list_prefix(rest)?;
    let bullet = parse_bullet(prefix, tail, indent.len().saturating_add(1));

    // A list marker with nothing after it is not a bullet: it has no marker
    // and no text, so it would only ever print as the empty parent of a task.
    if bullet.marker.is_none() && bullet.text.is_empty() {
        return None;
    }

    Some((bullet, columns(indent)))
}

/// The list marker a bullet line starts with, and the text after it.
///
/// `-` is the only unordered marker `bureau tasks` reads; numbered markers
/// (`1.`, `1)`) are read too, and their digits are kept so the listing prints
/// the record as it was written.
fn list_prefix(rest: &str) -> Option<(&str, &str)> {
    if let Some(tail) = rest.strip_prefix('-') {
        return Some(("-", tail));
    }

    ordered_marker(rest)
}

/// The numbered list marker at the start of `rest`, and the text after it.
///
/// `1.` and `1)` are both markers, and any run of digits is kept, so `10.` is
/// one marker rather than `1` followed by `0.`.
///
/// A marker may touch its text (`1.message`, `1.[x]`) as well as follow it with
/// whitespace (`1. message`). The one exception is a digit straight after the
/// delimiter: `1.5 million` and `1.2.3 message` are prose, because there is no
/// way to tell them from a decimal or a version number. `bureau doctor` warns
/// about the tight markers, since a Markdown reader shows those as text rather
/// than as a list.
#[must_use]
pub fn ordered_marker(rest: &str) -> Option<(&str, &str)> {
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }

    let after_digits = rest.get(digits..)?;
    let delimiter = after_digits.chars().next()?;
    if delimiter != '.' && delimiter != ')' {
        return None;
    }

    // The marker is the digits plus the delimiter; if both were read, the
    // text after it starts at the next byte.
    let prefix = rest.get(..digits.saturating_add(1))?;
    let tail = after_digits.get(1..)?;
    let decimal = tail
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit());

    (!decimal).then_some((prefix, tail))
}

/// How many columns of indentation `whitespace` is, a tab advancing to the
/// next tab stop.
fn columns(whitespace: &str) -> usize {
    let mut columns = 0;

    for character in whitespace.chars() {
        columns = match character {
            '\t' => next_tab_stop(columns),
            _ => columns.saturating_add(1),
        };
    }

    columns
}

/// The column `column` lands on when a tab is written there.
const fn next_tab_stop(column: usize) -> usize {
    column
        .saturating_div(TAB)
        .saturating_add(1)
        .saturating_mul(TAB)
}

/// A bullet's marker, text and column.
///
/// Any run of whitespace between the list marker and the task marker is
/// accepted, so `- [x]`, `-[x]`, `1. [x]` and `1.[x]` are the same task. This
/// is looser than `CommonMark` on purpose: a note that a stricter reader would
/// render as a paragraph is still a task here, because the user wrote a marker
/// on it.
fn parse_bullet(prefix: &str, tail: &str, column: usize) -> Bullet {
    let (_, rest) = split_indent(tail);

    match marker(rest) {
        Some((state, text)) => Bullet {
            marker: Some(state),
            prefix: prefix.to_owned(),
            text: bullet_text(text),
            column,
        },
        None => Bullet {
            marker: None,
            prefix: prefix.to_owned(),
            text: rest.trim_end_matches('\n').to_owned(),
            column,
        },
    }
}

/// The task marker at the start of a bullet's text, after any leading
/// whitespace, and the text after it.
///
/// This is the marker rule shared with `bureau doctor`; it is deliberately
/// the same as the one `parse_bullet` uses.
#[must_use]
pub fn task_marker(text: &str) -> Option<(State, &str)> {
    let (_, rest) = split_indent(text);
    marker(rest)
}

/// The marker a bullet's text starts with, and the text after it.
fn marker(rest: &str) -> Option<(State, &str)> {
    let mut characters = rest.chars();
    if characters.next()? != '[' {
        return None;
    }

    let state = State::from_symbol(characters.next()?)?;
    if characters.next()? != ']' {
        return None;
    }

    // The marker is three characters wide; if all three were read, the text
    // after it starts at the fourth.
    let text = rest
        .char_indices()
        .nth(3)
        .map_or("", |(offset, _)| rest.get(offset..).unwrap_or(""));

    Some((state, text))
}

/// `text` split into its leading whitespace and the rest.
fn split_indent(text: &str) -> (&str, &str) {
    text.find(|character: char| !character.is_ascii_whitespace())
        .map_or((text, ""), |start| text.split_at(start))
}

/// Trim a marker's text: a single separating space goes, the rest stays.
fn bullet_text(text: &str) -> String {
    text.strip_prefix(' ').unwrap_or(text).to_owned()
}

/// One node as a bullet line, at no indentation, in the colours for `section`.
///
/// A marker the section is about carries the colour, and the text after it is
/// left alone, so a line reads as a coloured marker rather than a coloured
/// sentence. Everything else -- a marker that belongs to another section, and a
/// bullet with no marker at all -- is context, and recedes whole. The stale
/// and held-up annotations are appended after the text, so the task itself
/// still reads as written.
fn render_bullet(
    node: &Node,
    section: Section,
    palette: Palette,
    stale_age: Option<u32>,
    held_up: Option<usize>,
) -> String {
    let hued = node
        .marker
        .and_then(|state| palette.marker(section, state).map(|style| (state, style)));

    let base = if let Some((state, style)) = hued {
        // Rebuilt around the marker rather than cut out of the plain line: the
        // marker is three characters wide by construction, and slicing text by
        // offset is exactly what this module does not do.
        let marker = style.paint(&format!("[{}]", state.symbol()));
        if node.text.is_empty() {
            format!("{} {marker}", node.prefix)
        } else {
            format!("{} {marker} {}", node.prefix, node.text)
        }
    } else {
        palette.context().paint(&plain_bullet(node))
    };

    annotate(
        base,
        stale_age,
        held_up,
        |age| palette.warning().paint(&stale_label(age)),
        |count| palette.warning().paint(&held_up_label(count)),
    )
}

/// One node's bullet as plain text, which is what the context style paints.
fn plain_bullet(node: &Node) -> String {
    match node.marker {
        Some(state) if node.text.is_empty() => format!("{} [{}]", node.prefix, state.symbol()),
        Some(state) => format!("{} [{}] {}", node.prefix, state.symbol(), node.text),
        None => format!("{} {}", node.prefix, node.text),
    }
}

/// One node's bullet with any stale or held-up annotation, still plain.
fn annotated_plain_bullet(node: &Node, stale_age: Option<u32>, held_up: Option<usize>) -> String {
    annotate(
        plain_bullet(node),
        stale_age,
        held_up,
        stale_label,
        held_up_label,
    )
}

/// Append the annotations to `base`, each drawn by its own style.
///
/// The two leading spaces are the separator: one space is how the task's own
/// text separates its words, so two is what says this is an annotation.
fn annotate(
    mut base: String,
    stale_age: Option<u32>,
    held_up: Option<usize>,
    stale_style: impl FnOnce(u32) -> String,
    held_up_style: impl FnOnce(usize) -> String,
) -> String {
    if let Some(age) = stale_age {
        base.push_str("  ");
        base.push_str(&stale_style(age));
    }

    if let Some(count) = held_up {
        base.push_str("  ");
        base.push_str(&held_up_style(count));
    }

    base
}

/// The plain text of a stale marker.
fn stale_label(age: u32) -> String {
    format!("[stale: {age}d]")
}

/// The plain text of a held-up count.
fn held_up_label(count: usize) -> String {
    format!("[held up: {count}]")
}

/// Whole days between `today` and `date`, never negative.
///
/// A date after today can only come from a clock that disagrees with the
/// history; it is shown as today rather than as a negative age.
fn days_between(today: NaiveDate, date: NaiveDate) -> u32 {
    let days = today.signed_duration_since(date).num_days();
    u32::try_from(days.max(0)).unwrap_or(u32::MAX)
}

/// A line at `depth`, two spaces per level.
fn indent(line: &str, depth: usize) -> String {
    let mut indented =
        String::with_capacity(line.len().saturating_add(depth.saturating_mul(LEVEL)));
    for _ in 0..depth {
        indented.push_str("  ");
    }
    indented.push_str(line);
    indented
}

#[cfg(test)]
mod tests {
    use chrono::Days;

    use super::*;

    /// A calendar day, spelled out so a test reads as the day it means.
    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    /// `today` minus `days`.
    fn days_ago(today: NaiveDate, days: u64) -> NaiveDate {
        today
            .checked_sub_days(Days::new(days))
            .unwrap_or_else(|| panic!("{days} days before {today} is not a date"))
    }

    /// A stale setup from one date per line.
    fn stale_lines(dates: &[Option<NaiveDate>], today: NaiveDate, only: bool) -> Stale<'_> {
        Stale {
            ages: Ages::Lines(dates),
            today,
            threshold: STALE_DAYS,
            only,
        }
    }

    /// A stale setup where every line has the same date.
    fn stale_uniform(date: NaiveDate, today: NaiveDate, only: bool) -> Stale<'static> {
        Stale {
            ages: Ages::Uniform(date),
            today,
            threshold: STALE_DAYS,
            only,
        }
    }

    /// The lines one section prints with ages.
    fn rendered_stale(
        content: &str,
        section: Section,
        scope: Scope,
        stale: Stale<'_>,
    ) -> Vec<String> {
        Tree::parse(content).render_with(section, scope, Palette::OFF, Some(stale))
    }

    /// The dossier the spec works through, task for task.
    const DOSSIER: &str = "\
# 1234 - refactor authentication
- Some context
- Random comment
  - [ ] Ask Tom how he'd do X
- [x] Check current auth docs
- [o] Split auth.rs into more modules
  - [x] Data structures
  - [o] Logic
    - I only need to fix a few more bugs
  - [?] API: waiting to talk with John about this
- [.] Update docs
- [x] Create tests
  - [o] Data structures
    - [x] Happy path
    - [ ] \"Evil\" path: malformed data, etc
  - [x] Logic
  - [?] API: waiting to talk with John about this
- [-] Ask boss about task: nah, he's on vacation the whole month
";

    /// The lines `section` prints for `content` in a plain run.
    fn rendered(content: &str, section: Section) -> Vec<String> {
        rendered_with(content, section, Scope::Actions)
    }

    /// The same, with the scope spelled out.
    fn rendered_with(content: &str, section: Section, scope: Scope) -> Vec<String> {
        rendered_in(content, section, scope, Palette::OFF)
    }

    /// The same, in the colours a terminal would be given.
    fn rendered_in(content: &str, section: Section, scope: Scope, palette: Palette) -> Vec<String> {
        Tree::parse(content).render(section, scope, palette)
    }

    /// The lines an outline prints for a section in a plain run.
    fn outlined(content: &str, kind: SourceKind, section: Section) -> Vec<String> {
        outlined_with(content, kind, section, Scope::Actions)
    }

    /// The same, with the scope spelled out.
    fn outlined_with(
        content: &str,
        kind: SourceKind,
        section: Section,
        scope: Scope,
    ) -> Vec<String> {
        Outline::parse(content).render(kind, section, scope, Palette::OFF)
    }

    /// The lines `section` prints, as owned strings.
    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn a_stale_task_prints_its_age_after_two_spaces() {
        let today = day(2026, 10, 1);
        let content = "- [ ] old task\n- [ ] new task\n";
        let dates = [Some(days_ago(today, 70)), Some(days_ago(today, 1))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Actionable,
                Scope::Actions,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [ ] old task  [stale: 70d]", "- [ ] new task"])
        );
    }

    #[test]
    fn the_newest_bullet_in_a_subtree_keeps_its_task_fresh() {
        let today = day(2026, 10, 1);
        let content = "- [ ] parent\n  - [ ] child\n  - a note\n";
        let dates = [
            Some(days_ago(today, 100)),
            Some(days_ago(today, 5)),
            Some(days_ago(today, 2)),
        ];

        assert_eq!(
            rendered_stale(
                content,
                Section::Actionable,
                Scope::Actions,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [ ] parent", "  - [ ] child"])
        );
    }

    #[test]
    fn a_stale_child_under_a_fresh_parent_is_marked_on_its_own_line() {
        let today = day(2026, 10, 1);
        let content = "- [ ] parent\n  - [ ] child\n";
        let dates = [Some(days_ago(today, 1)), Some(days_ago(today, 70))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Actionable,
                Scope::Actions,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [ ] parent", "  - [ ] child  [stale: 70d]"])
        );
    }

    #[test]
    fn thirty_days_is_stale_and_twenty_nine_is_not() {
        let today = day(2026, 10, 1);
        let content = "- [ ] thirty\n- [ ] twenty-nine\n";
        let dates = [Some(days_ago(today, 30)), Some(days_ago(today, 29))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Actionable,
                Scope::Actions,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [ ] thirty  [stale: 30d]", "- [ ] twenty-nine"])
        );
    }

    #[test]
    fn a_finished_task_is_never_stale() {
        let today = day(2026, 10, 1);
        let dates = [Some(days_ago(today, 100))];

        assert_eq!(
            rendered_stale(
                "- [x] done\n",
                Section::Finished,
                Scope::All,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [x] done"])
        );
    }

    #[test]
    fn the_stale_scope_widens_blocked_and_keeps_fresh_ancestors_as_context() {
        let today = day(2026, 10, 1);
        let content = "- [?] wait\n  - [ ] child\n";
        let dates = [Some(days_ago(today, 1)), Some(days_ago(today, 70))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Blocked,
                Scope::Stale,
                stale_lines(&dates, today, true),
            ),
            lines(&["- [?] wait", "  - [ ] child  [stale: 70d]"])
        );
    }

    #[test]
    fn a_uniform_date_marks_every_old_task_in_an_entry() {
        let today = day(2026, 10, 1);
        let old = days_ago(today, 70);

        assert_eq!(
            rendered_stale(
                "- [ ] old\n- [ ] child\n",
                Section::Actionable,
                Scope::Actions,
                stale_uniform(old, today, false),
            ),
            lines(&["- [ ] old  [stale: 70d]", "- [ ] child  [stale: 70d]"])
        );
    }

    #[test]
    fn stale_stats_report_the_oldest_and_the_count() {
        let today = day(2026, 10, 1);
        let content = "- [ ] old\n- [ ] newer\n- [ ] fresh\n";
        let dates = [
            Some(days_ago(today, 70)),
            Some(days_ago(today, 40)),
            Some(days_ago(today, 2)),
        ];

        assert_eq!(
            Tree::parse(content).stale_stats(stale_lines(&dates, today, false)),
            StaleStats {
                oldest: Some(70),
                count: 2,
            }
        );
    }

    #[test]
    fn a_stale_marker_is_bold_yellow_and_its_text_is_plain() {
        let today = day(2026, 10, 1);
        let dates = [Some(days_ago(today, 70))];

        let out = Tree::parse("- [ ] old\n").render_with(
            Section::Actionable,
            Scope::Actions,
            Palette::ON,
            Some(stale_lines(&dates, today, false)),
        );

        let line = out.first().unwrap_or_else(|| panic!("no line in {out:?}"));
        assert!(line.contains("\x1b[1;33m[stale: 70d]\x1b[0m"), "{line:?}");
        assert!(
            line.contains(" old  \x1b[1;33m"),
            "the text stays plain: {line:?}"
        );
    }

    #[test]
    fn a_held_up_count_is_bold_yellow_and_the_text_is_plain() {
        let out = Tree::parse("- [?] wait\n  - [ ] child\n").render(
            Section::Blocked,
            Scope::Actions,
            Palette::ON,
        );

        let line = out.first().unwrap_or_else(|| panic!("no line in {out:?}"));
        assert!(line.contains("\x1b[1;33m[held up: 1]\x1b[0m"), "{line:?}");
        assert!(
            line.contains(" wait  \x1b[1;33m"),
            "the text stays plain: {line:?}"
        );
    }

    #[test]
    fn a_future_date_is_zero_days_old() {
        let today = day(2026, 10, 1);
        let future = today.checked_add_days(Days::new(2)).unwrap_or(today);

        assert_eq!(days_between(today, future), 0);
        assert_eq!(days_between(today, today), 0);
        assert_eq!(days_between(today, days_ago(today, 7)), 7);
    }

    #[test]
    fn a_wait_announces_the_work_it_hides() {
        let content = "- [?] wait\n  - [ ] one\n  - [ ] two\n  - [x] done\n";

        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&["- [?] wait  [held up: 2]"])
        );
    }

    #[test]
    fn all_shows_the_held_up_work_without_a_count() {
        let content = "- [?] wait\n  - [ ] one\n  - [ ] two\n";

        assert_eq!(
            rendered_with(content, Section::Blocked, Scope::All),
            lines(&["- [?] wait", "  - [ ] one", "  - [ ] two"])
        );
    }

    #[test]
    fn a_nested_wait_counts_its_own_work_too() {
        let content = "- [?] outer\n  - [?] inner\n    - [ ] child\n";

        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&["- [?] outer  [held up: 2]", "  - [?] inner  [held up: 1]",])
        );
    }

    #[test]
    fn a_stale_wait_gets_both_markers_in_order() {
        let today = day(2026, 10, 1);
        let content = "- [?] wait\n  - [ ] child\n";
        let dates = [Some(days_ago(today, 70)), Some(days_ago(today, 70))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Blocked,
                Scope::Actions,
                stale_lines(&dates, today, false),
            ),
            lines(&["- [?] wait  [stale: 70d]  [held up: 1]"])
        );
    }

    #[test]
    fn the_stale_view_does_not_announce_held_up_work() {
        let today = day(2026, 10, 1);
        let content = "- [?] wait\n  - [ ] child\n";
        let dates = [Some(days_ago(today, 1)), Some(days_ago(today, 70))];

        assert_eq!(
            rendered_stale(
                content,
                Section::Blocked,
                Scope::Stale,
                stale_lines(&dates, today, true),
            ),
            lines(&["- [?] wait", "  - [ ] child  [stale: 70d]"])
        );
    }

    #[test]
    fn a_finished_child_is_not_held_up() {
        let content = "- [?] wait\n  - [x] done\n  - [ ] open\n";

        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&["- [?] wait  [held up: 1]"])
        );
    }

    #[test]
    fn reads_every_marker() {
        assert_eq!(State::from_symbol(' '), Some(State::Todo));
        assert_eq!(State::from_symbol('.'), Some(State::Doing));
        assert_eq!(State::from_symbol('o'), Some(State::Almost));
        assert_eq!(State::from_symbol('?'), Some(State::Waiting));
        assert_eq!(State::from_symbol('x'), Some(State::Done));
        assert_eq!(State::from_symbol('-'), Some(State::Cancelled));
        assert_eq!(State::from_symbol('X'), None);
        assert_eq!(State::from_symbol('!'), None);
    }

    #[test]
    fn every_marker_round_trips() {
        for state in [
            State::Todo,
            State::Doing,
            State::Almost,
            State::Waiting,
            State::Done,
            State::Cancelled,
        ] {
            assert_eq!(State::from_symbol(state.symbol()), Some(state));
        }
    }

    #[test]
    fn accepts_any_run_of_whitespace_after_the_dash() {
        let expected = lines(&["- [x] Done"]);

        assert_eq!(rendered("- [x] Done\n", Section::Finished), expected);
        assert_eq!(rendered("-[x] Done\n", Section::Finished), expected);
        assert_eq!(rendered("-  [x] Done\n", Section::Finished), expected);
        assert_eq!(rendered("-\t[x] Done\n", Section::Finished), expected);
    }

    #[test]
    fn accepts_numbered_markers_with_or_without_space() {
        let expected = lines(&["1. [x] Done"]);

        assert_eq!(rendered("1. [x] Done\n", Section::Finished), expected);
        assert_eq!(rendered("1.[x] Done\n", Section::Finished), expected);
        assert_eq!(
            rendered("1)  [x] Done\n", Section::Finished),
            lines(&["1) [x] Done"])
        );
        assert_eq!(rendered("1.\t[x] Done\n", Section::Finished), expected);
    }

    #[test]
    fn a_numbered_marker_keeps_every_digit() {
        assert_eq!(
            rendered("10.[x] Done\n", Section::Finished),
            lines(&["10. [x] Done"])
        );
        assert_eq!(
            rendered("007) [x] Done\n", Section::Finished),
            lines(&["007) [x] Done"])
        );
    }

    #[test]
    fn numbered_tasks_nest_under_a_dash_task_and_keep_their_numbers() {
        let content = "\
- [ ] task
  1. [ ] task1
  2. [ ] task2
  3. [ ] task3
";
        let expected = lines(&[
            "- [ ] task",
            "  1. [ ] task1",
            "  2. [ ] task2",
            "  3. [ ] task3",
        ]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn skipped_numbers_are_not_renumbered() {
        // `--all` off, so the finished `3.` is left out: the next task keeps
        // the number it was written with rather than closing the gap.
        let content = "- [ ] a\n  1. [ ] one\n  3. [x] three\n  7. [ ] seven\n";
        let expected = lines(&["- [ ] a", "  1. [ ] one", "  7. [ ] seven"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_numbered_prose_bullet_parents_a_task() {
        let content = "1. Context\n  1. [ ] task\n";
        let expected = lines(&["1. Context", "  1. [ ] task"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_bare_number_marker_is_nothing() {
        assert_eq!(rendered("1.\n", Section::Actionable), Vec::<String>::new());
        assert_eq!(
            rendered("1.   \n", Section::Actionable),
            Vec::<String>::new()
        );
    }

    #[test]
    fn decimal_prose_is_not_a_numbered_bullet() {
        // A digit straight after the delimiter is prose, not a marker:
        // `1.5 million` and `1.2.3 notes` have no space to separate them from
        // a decimal or a version.
        assert_eq!(
            rendered("1.5 million things\n", Section::Actionable),
            Vec::<String>::new()
        );
        assert_eq!(
            rendered("1.2.3 notes\n", Section::Actionable),
            Vec::<String>::new()
        );
        assert_eq!(
            rendered("2026.09.20 notes\n", Section::Actionable),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_numbered_empty_marker_is_a_task() {
        assert_eq!(rendered("1.[ ]\n", Section::Actionable), lines(&["1. [ ]"]));
        assert_eq!(
            rendered("1. [o]\n", Section::Actionable),
            lines(&["1. [o]"])
        );
    }

    #[test]
    fn a_tight_dash_bullet_parents_a_task() {
        let content = "-message\n  - [ ] child\n";
        let expected = lines(&["- message", "  - [ ] child"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_tight_numbered_bullet_parents_a_task() {
        let content = "1.message\n  - [ ] child\n";
        let expected = lines(&["1. message", "  - [ ] child"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_tight_paren_marker_follows_the_same_rule() {
        let content = "1)message\n  - [ ] child\n";
        let expected = lines(&["1) message", "  - [ ] child"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
        assert_eq!(
            rendered("1)2 notes\n", Section::Actionable),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_marker_only_starts_a_task() {
        assert_eq!(
            rendered("- I should check [x] later\n", Section::Finished),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_unknown_symbol_is_prose() {
        assert_eq!(
            rendered("- [X] Done\n", Section::Finished),
            Vec::<String>::new()
        );
        assert_eq!(
            rendered("- [!] Urgent\n", Section::Actionable),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_bare_dash_is_nothing() {
        assert_eq!(rendered("-\n", Section::Actionable), Vec::<String>::new());
        assert_eq!(
            rendered("-   \n", Section::Actionable),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_bare_dash_does_not_parent_a_task() {
        // The dash is ignored like any other non-bullet line, so the task
        // under it is a root rather than a child of nothing.
        let content = "-\n  - [ ] A\n";

        assert_eq!(rendered(content, Section::Actionable), lines(&["- [ ] A"]));
    }

    #[test]
    fn an_empty_marker_is_a_task() {
        assert_eq!(rendered("- [ ]\n", Section::Actionable), lines(&["- [ ]"]));
        assert_eq!(rendered("- [o]\n", Section::Actionable), lines(&["- [o]"]));
    }

    #[test]
    fn indentation_width_is_not_assumed() {
        // Two, four and eight spaces all nest one level.
        for indent in ["  ", "    ", "        "] {
            let content = format!("- [o] A\n{indent}- [ ] B\n");
            let expected = lines(&["- [o] A", "  - [ ] B"]);

            assert_eq!(rendered(&content, Section::Actionable), expected);
        }
    }

    #[test]
    fn sibling_indentation_makes_siblings_at_any_width() {
        // Four spaces is one level here, so the two deeper bullets are
        // siblings and neither is the other's child.
        let content = "- [ ] a\n- [ ] b\n    - [ ] c\n    - [ ] d\n";
        let expected = lines(&["- [ ] a", "- [ ] b", "  - [ ] c", "  - [ ] d"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn the_same_indentation_at_a_greater_depth_makes_siblings() {
        // The reported bug: `c` must not push `d` a level deeper each time.
        let content = "- [o] A\n      - [ ] B\n      - [ ] C\n";
        let expected = lines(&["- [o] A", "  - [ ] B", "  - [ ] C"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_tab_nests_one_level_deep() {
        let content = "- [o] A\n\t- [ ] B\n";
        let expected = lines(&["- [o] A", "  - [ ] B"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_deeper_indentation_that_is_not_a_multiple_still_nests() {
        // Odd widths are not rounded to a level: deeper is deeper.
        let content = "- [o] A\n   - [ ] B\n       - [ ] C\n";
        let expected = lines(&["- [o] A", "  - [ ] B", "    - [ ] C"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_file_starting_deep_keeps_its_depth() {
        // Nothing above it is shallower, so it is a root -- but a bullet under
        // it is still one level deeper rather than level with it.
        let content = "        - [ ] Deep\n        - [ ] Sibling\n";
        let expected = lines(&["- [ ] Deep", "- [ ] Sibling"]);

        assert_eq!(rendered(content, Section::Actionable), expected);

        let nested = "        - [ ] Deep\n            - [ ] Deeper\n";
        let expected = lines(&["- [ ] Deep", "  - [ ] Deeper"]);

        assert_eq!(rendered(nested, Section::Actionable), expected);
    }

    #[test]
    fn blank_lines_and_continuations_do_not_disturb_the_tree() {
        let content = "\
- [o] A

  - [ ] B
    a continuation line
  - [ ] C
";
        let expected = lines(&["- [o] A", "  - [ ] B", "  - [ ] C"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn headings_are_ignored() {
        let content = "## Pending\n- [ ] A\n\n## Completed\n- [x] B\n";

        assert_eq!(rendered(content, Section::Actionable), lines(&["- [ ] A"]));
        assert_eq!(rendered(content, Section::Finished), lines(&["- [x] B"]));
    }

    #[test]
    fn an_outline_prints_only_headings_with_tasks_in_the_section() {
        let content = "\
# Trip
## Affected Systems
- Laptop
## Pending
### before the trip
- [ ] pack
### during the trip
- [.] drive
## Completed
### before the trip
- [x] book
## Worklog
- a note
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&[
                "### before the trip",
                "- [ ] pack",
                "### during the trip",
                "- [.] drive",
            ])
        );
        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Finished),
            lines(&["### before the trip", "- [x] book"])
        );
        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Blocked),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_note_heading_is_plain_even_with_colour() {
        let content = "\
## Pending
### before the trip
- [ ] pack
";
        let rendered = Outline::parse(content).render(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
            Palette::ON,
        );

        assert_eq!(
            rendered,
            vec![
                "### before the trip".to_owned(),
                "- \x1b[34m[ ]\x1b[0m pack".to_owned(),
            ]
        );
    }

    #[test]
    fn a_second_outermost_group_keeps_a_hidden_heading() {
        let content = "\
## Pending
### before the trip
- [ ] pack
## Bugs
- [ ] fix crash
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&[
                "## Pending",
                "### before the trip",
                "- [ ] pack",
                "## Bugs",
                "- [ ] fix crash",
            ])
        );
    }

    #[test]
    fn a_hidden_heading_is_specific_to_its_section() {
        let pending = "## Pending\n- [x] done\n";
        assert_eq!(
            outlined(pending, SourceKind::Dossier, Section::Finished),
            lines(&["## Pending", "- [x] done"])
        );

        let completed = "## Completed\n- [ ] misplaced\n";
        assert_eq!(
            outlined(completed, SourceKind::Dossier, Section::Actionable),
            lines(&["## Completed", "- [ ] misplaced"])
        );
    }

    #[test]
    fn the_relevant_heading_differs_per_section() {
        let content = "\
## Pending
### before the trip
- [ ] pack
### during the trip
- [?] wait
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["### before the trip", "- [ ] pack"])
        );
        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Blocked),
            lines(&["### during the trip", "- [?] wait"])
        );
    }

    #[test]
    fn notes_are_hidden_only_in_entries() {
        let single = "## Notes\n- [ ] buy shampoo\n";

        assert_eq!(
            outlined(single, SourceKind::Entry, Section::Actionable),
            lines(&["- [ ] buy shampoo"])
        );
        assert_eq!(
            outlined(single, SourceKind::Dossier, Section::Actionable),
            lines(&["## Notes", "- [ ] buy shampoo"])
        );

        let multiple = "\
## Notes
- [ ] buy shampoo
## Meeting
- [ ] prep slides
";
        assert_eq!(
            outlined(multiple, SourceKind::Entry, Section::Actionable),
            lines(&[
                "## Notes",
                "- [ ] buy shampoo",
                "## Meeting",
                "- [ ] prep slides",
            ])
        );
    }

    #[test]
    fn a_heading_is_a_task_boundary() {
        let content = "\
- [.] parent
## Section
  - [ ] child
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["- [.] parent", "## Section", "- [ ] child"])
        );
    }

    #[test]
    fn tasks_before_the_first_heading_stop_it_being_hidden() {
        let content = "\
- [ ] loose
## Pending
- [ ] pending
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["- [ ] loose", "## Pending", "- [ ] pending"])
        );
    }

    #[test]
    fn a_heading_with_no_tasks_is_not_printed() {
        let content = "\
## Description
just prose
## Pending
- [ ] task
";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["- [ ] task"])
        );
    }

    #[test]
    fn a_hidden_heading_is_matched_without_case() {
        let content = "## pending\n- [ ] task\n";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["- [ ] task"])
        );
    }

    #[test]
    fn a_closing_sequence_does_not_stop_a_heading_being_hidden() {
        let content = "## Pending ##\n- [ ] task\n";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["- [ ] task"])
        );
    }

    #[test]
    fn a_deeper_generic_heading_is_not_hidden() {
        let content = "### Pending\n- [ ] task\n";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["### Pending", "- [ ] task"])
        );
    }

    #[test]
    fn a_tab_after_the_hashes_still_makes_a_section() {
        let content = "##\tPending\n###\tbefore\n- [ ] task\n";

        assert_eq!(
            outlined(content, SourceKind::Dossier, Section::Actionable),
            lines(&["###\tbefore", "- [ ] task"])
        );
    }

    #[test]
    fn all_scope_prints_the_branch_under_a_wait_beneath_a_hidden_heading() {
        let content = "\
## Pending
- [?] waiting
  - [ ] branch
";

        assert_eq!(
            outlined_with(content, SourceKind::Dossier, Section::Blocked, Scope::All),
            lines(&["- [?] waiting", "  - [ ] branch"])
        );
        assert_eq!(
            outlined_with(
                content,
                SourceKind::Dossier,
                Section::Blocked,
                Scope::Actions
            ),
            lines(&["- [?] waiting  [held up: 1]"])
        );
    }

    #[test]
    fn a_finished_parent_with_unfinished_work_prints_its_open_chain() {
        let content = "\
- [x] Create tests
  - [x] Logic
  - [o] Data structures
    - [ ] Evil path
";
        let expected = lines(&[
            "- [x] Create tests",
            "  - [o] Data structures",
            "    - [ ] Evil path",
        ]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_closed_task_with_only_a_wait_under_it_is_not_actionable() {
        // The wait belongs in `BLOCKED`, with the closed task above it as its
        // chain. It does not make the closed task work that can be picked up.
        let content = "\
- [o] Split auth.rs
  - [x] Data structures
    - [?] API: waiting
  - [ ] Logic
";
        let expected = lines(&["- [o] Split auth.rs", "  - [ ] Logic"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&[
                "- [o] Split auth.rs",
                "  - [x] Data structures",
                "    - [?] API: waiting",
            ])
        );
    }

    #[test]
    fn a_closed_task_with_open_work_under_it_is_not_blocked() {
        // The open work under the closed task is actionable; nothing under it
        // is blocked, so `BLOCKED` has no reason to name it or its chain.
        let content = "- [?] Waiting on John\n- [x] Try the mock server\n  - [ ] Check again\n";

        for scope in [Scope::Actions, Scope::All] {
            assert_eq!(
                rendered_with(content, Section::Blocked, scope),
                lines(&["- [?] Waiting on John"])
            );
        }
        assert_eq!(
            rendered(content, Section::Actionable),
            lines(&["- [x] Try the mock server", "  - [ ] Check again"])
        );
    }

    #[test]
    fn a_closed_child_of_an_open_task_never_prints() {
        let content = "- [o] Split auth.rs\n  - [x] Data structures\n  - [o] Logic\n";
        let expected = lines(&["- [o] Split auth.rs", "  - [o] Logic"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn an_outdented_bullet_nests_under_the_last_shallower_one() {
        let content = "- [.] A\n    - [ ] B\n  - [ ] C\n- [ ] D\n";
        let expected = lines(&["- [.] A", "  - [ ] B", "  - [ ] C", "- [ ] D"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_non_task_ancestor_prints_its_chain() {
        let content = "- Random message\n  - Some context\n    - [ ] Random task\n";
        let expected = lines(&[
            "- Random message",
            "  - Some context",
            "    - [ ] Random task",
        ]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_non_task_annotation_does_not_print() {
        let content = "- [o] Ask about the call\n  - he is back on Monday\n";

        // The task is pending, so it prints; the note under it is not a task
        // and is not on the way to one, so it does not.
        assert_eq!(
            rendered(content, Section::Actionable),
            lines(&["- [o] Ask about the call"])
        );

        let waiting = "- [?] Waiting on John\n  - note about the call\n";
        assert_eq!(
            rendered(waiting, Section::Blocked),
            lines(&["- [?] Waiting on John"])
        );
    }

    #[test]
    fn a_blocked_child_leaves_its_open_parent_actionable() {
        let content = "- [o] Split auth.rs\n  - [?] API: waiting\n";
        let blocked = lines(&["- [o] Split auth.rs", "  - [?] API: waiting"]);

        assert_eq!(rendered(content, Section::Blocked), blocked);
        // The parent is in progress on its own account, so it stays workable
        // even when the one thing left under it is not. Only the waiting child
        // is missing from the section.
        assert_eq!(
            rendered(content, Section::Actionable),
            lines(&["- [o] Split auth.rs"])
        );
    }

    #[test]
    fn a_finished_child_leaves_its_open_parent_actionable() {
        // A parent can be more than the sum of its children: `A` is not done
        // just because `X` and `Y` are.
        let content = "- [.] Implement feat A\n  - [x] Do X\n  - [x] Do Y\n";

        assert_eq!(
            rendered(content, Section::Actionable),
            lines(&["- [.] Implement feat A"])
        );
    }

    #[test]
    fn a_waiting_task_is_not_pending_whatever_is_under_it() {
        let content = "- [?] Waiting on John\n  - [ ] A\n";

        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&["- [?] Waiting on John  [held up: 1]"])
        );
        // The child is blocked too, so it can be neither picked up nor listed
        // as a wait. `--all` is how it gets asked for.
        assert_eq!(rendered(content, Section::Actionable), Vec::<String>::new());
    }

    #[test]
    fn an_open_sibling_of_a_waiting_task_is_still_pending() {
        let content = "- [o] Split auth.rs\n  - [?] API: waiting\n  - [ ] Logic\n";
        let pending = lines(&["- [o] Split auth.rs", "  - [ ] Logic"]);

        assert_eq!(rendered(content, Section::Actionable), pending);
    }

    #[test]
    fn a_block_hides_the_branch_it_holds_up() {
        let content = "- [?] Waiting on John\n  - [ ] A\n    - [ ] B\n";

        // The wait is listed on its own: the work under it is neither
        // actionable nor a wait, so a plain run has nothing to say about it.
        assert_eq!(
            rendered(content, Section::Blocked),
            lines(&["- [?] Waiting on John  [held up: 2]"])
        );
    }

    #[test]
    fn all_lists_the_branch_a_wait_holds_up() {
        let content = "- [?] Waiting on John\n  - [ ] A\n    - [ ] B\n";
        let expected = lines(&["- [?] Waiting on John", "  - [ ] A", "    - [ ] B"]);

        assert_eq!(
            rendered_with(content, Section::Blocked, Scope::All),
            expected
        );
    }

    #[test]
    fn a_wait_under_a_wait_prints_with_the_chain_to_it() {
        let content = "- [?] outer\n  - [ ] mid\n    - [?] inner\n";
        let expected = lines(&[
            "- [?] outer  [held up: 2]",
            "  - [ ] mid",
            "    - [?] inner",
        ]);

        // `mid` is not a wait, but it is the link to one, so it prints. This
        // needs no `--all`, because the inner `[?]` is a match of its own.
        assert_eq!(rendered(content, Section::Blocked), expected);
    }

    #[test]
    fn a_finished_task_under_a_blocked_one_is_not_listed_as_blocked() {
        let content = "- [?] Waiting on John\n  - [x] Filed the ticket\n";

        // Closed work stays out of `BLOCKED` at either width: `--all` widens
        // the branch a wait holds up, it does not put finished tasks in it.
        for scope in [Scope::Actions, Scope::All] {
            assert_eq!(
                rendered_with(content, Section::Blocked, scope),
                lines(&["- [?] Waiting on John"])
            );
        }
    }

    #[test]
    fn a_finished_task_with_unfinished_work_is_not_finished() {
        let content = "- [x] Create tests\n  - [o] Data structures\n";

        assert!(
            rendered(content, Section::Finished).is_empty(),
            "a closed task with work left under it is not over"
        );
    }

    #[test]
    fn a_closed_subtree_under_an_excluded_one_stays_out() {
        let content = "\
- [x] Create tests
  - [o] Data structures
    - [x] Happy path
";
        assert!(
            rendered(content, Section::Finished).is_empty(),
            "the path to a closed task runs through an excluded one"
        );
    }

    #[test]
    fn a_cancelled_task_with_unfinished_work_is_not_finished() {
        assert_eq!(
            rendered("- [-] Dropped\n  - [ ] Still here\n", Section::Finished),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_deep_unfinished_task_excludes_its_whole_chain() {
        assert_eq!(
            rendered("- [x] A\n  - [x] B\n    - [ ] C\n", Section::Finished),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_closed_task_with_a_closed_child_is_finished() {
        let content = "- [x] A\n  - [x] B\n  - [-] C\n";
        let expected = lines(&["- [x] A", "  - [x] B", "  - [-] C"]);

        assert_eq!(rendered(content, Section::Finished), expected);
    }

    #[test]
    fn an_unfinished_ancestor_of_a_closed_task_prints_with_its_own_marker() {
        let content = "- [o] Split auth.rs\n  - [x] Data structures\n";
        let expected = lines(&["- [o] Split auth.rs", "  - [x] Data structures"]);

        assert_eq!(rendered(content, Section::Finished), expected);
    }

    #[test]
    fn a_sibling_of_a_match_never_prints() {
        let content = "- [o] Split auth.rs\n  - [x] Data structures\n  - [ ] Logic\n";
        let expected = lines(&["- [o] Split auth.rs", "  - [ ] Logic"]);

        assert_eq!(rendered(content, Section::Actionable), expected);
    }

    #[test]
    fn a_dossier_with_no_tasks_prints_nothing() {
        let content = "# Notes\n- just a note\n- Another comment\n";

        assert_eq!(rendered(content, Section::Actionable), Vec::<String>::new());
        assert_eq!(rendered(content, Section::Blocked), Vec::<String>::new());
        assert_eq!(rendered(content, Section::Finished), Vec::<String>::new());
    }

    #[test]
    fn renders_the_worked_example_section_by_section() {
        // `- Some context` and `- [x] Check current auth docs` are the two
        // bullets of the example that print nowhere: the first has no task
        // under it, and the second is finished with nothing left below it.
        let pending = lines(&[
            "- Random comment",
            "  - [ ] Ask Tom how he'd do X",
            "- [o] Split auth.rs into more modules",
            "  - [o] Logic",
            "- [.] Update docs",
            "- [x] Create tests",
            "  - [o] Data structures",
            "    - [ ] \"Evil\" path: malformed data, etc",
        ]);
        let blocked = lines(&[
            "- [o] Split auth.rs into more modules",
            "  - [?] API: waiting to talk with John about this",
            "- [x] Create tests",
            "  - [?] API: waiting to talk with John about this",
        ]);
        let finished = lines(&[
            "- [x] Check current auth docs",
            "- [o] Split auth.rs into more modules",
            "  - [x] Data structures",
            "- [-] Ask boss about task: nah, he's on vacation the whole month",
        ]);

        assert_eq!(rendered(DOSSIER, Section::Actionable), pending);
        assert_eq!(rendered(DOSSIER, Section::Blocked), blocked);
        assert_eq!(rendered(DOSSIER, Section::Finished), finished);
    }

    #[test]
    fn colour_marks_the_marker_and_dims_the_context() {
        // `[o] A` is the work; `[x] B` is only the way to `[ ] C`, so it
        // recedes whole while the marker it leads to keeps its hue.
        let content = "- [o] A\n  - [x] B\n    - [ ] C\n- [ ]\n";
        let expected = lines(&[
            "- \x1b[36m[o]\x1b[0m A",
            "  \x1b[2m- [x] B\x1b[0m",
            "    - \x1b[34m[ ]\x1b[0m C",
            "- \x1b[34m[ ]\x1b[0m",
        ]);

        assert_eq!(
            rendered_in(content, Section::Actionable, Scope::Actions, Palette::ON),
            expected
        );
    }

    #[test]
    fn colour_dims_a_bullet_with_no_marker() {
        let content = "- prose\n  - [ ] task\n";
        let expected = lines(&["\x1b[2m- prose\x1b[0m", "  - \x1b[34m[ ]\x1b[0m task"]);

        assert_eq!(
            rendered_in(content, Section::Actionable, Scope::Actions, Palette::ON),
            expected
        );
    }

    #[test]
    fn colour_keeps_the_wider_blocked_branch_dim() {
        // `--all` matches the held-up task, but the section's own marker is the
        // wait, so only that line takes the hue.
        let content = "- [?] Waiting\n  - [ ] Held up\n";
        let expected = lines(&[
            "- \x1b[35m[?]\x1b[0m Waiting",
            "  \x1b[2m- [ ] Held up\x1b[0m",
        ]);

        assert_eq!(
            rendered_in(content, Section::Blocked, Scope::All, Palette::ON),
            expected
        );
    }

    #[test]
    fn colour_marks_a_numbered_tasks_marker() {
        let content = "1. [ ] task\n";
        let expected = lines(&["1. \x1b[34m[ ]\x1b[0m task"]);

        assert_eq!(
            rendered_in(content, Section::Actionable, Scope::Actions, Palette::ON),
            expected
        );
    }

    #[test]
    fn colour_off_prints_exactly_the_plain_lines() {
        let content = "- [o] A\n  - [x] B\n    - [ ] C\n- prose\n";

        assert_eq!(
            rendered_in(content, Section::Actionable, Scope::Actions, Palette::OFF),
            rendered(content, Section::Actionable)
        );
    }

    #[test]
    fn markers_are_read_off_the_tree() {
        let tree = Tree::parse("- [ ] A\n  - [x] B\n- plain\n");

        assert_eq!(tree.marker(0), Some(State::Todo));
        assert_eq!(tree.marker(1), Some(State::Done));
        assert_eq!(tree.marker(2), None);
    }

    #[test]
    fn render_all_prints_every_bullet_in_document_order_and_plain() {
        let content = "- prose\n  - [ ] todo\n- [x] done\n    - [o] almost\n";
        let expected = lines(&["- prose", "  - [ ] todo", "- [x] done", "  - [o] almost"]);

        assert_eq!(Tree::parse(content).render_all(), expected);
    }

    #[test]
    fn render_all_keeps_numbered_bullets_and_their_numbers() {
        let content = "1. prose\n  1. [ ] todo\n- [x] done\n";
        let expected = lines(&["1. prose", "  1. [ ] todo", "- [x] done"]);

        assert_eq!(Tree::parse(content).render_all(), expected);
    }

    #[test]
    fn render_all_prints_tight_markers_with_their_space() {
        let content = "-message\n1.message\n  1.[ ] task\n";
        let expected = lines(&["- message", "1. message", "  1. [ ] task"]);

        assert_eq!(Tree::parse(content).render_all(), expected);
    }

    #[test]
    fn fenced_examples_are_not_tasks() {
        let content = "\
- [ ] real
```markdown
- [ ] example
  - [x] nested example
```
- [x] also real
~~~
- [?] tilde example
~~~
";
        let expected = lines(&["- [ ] real", "- [x] also real"]);

        assert_eq!(Tree::parse(content).render_all(), expected);
    }

    #[test]
    fn render_all_leaves_every_marker_unpainted() {
        let content = "- [ ] todo\n- [.] doing\n- [o] almost\n- [?] waiting\n- [x] done\n";
        let expected = lines(&[
            "- [ ] todo",
            "- [.] doing",
            "- [o] almost",
            "- [?] waiting",
            "- [x] done",
        ]);

        assert_eq!(Tree::parse(content).render_all(), expected);
    }

    #[test]
    fn a_tree_keeps_the_line_and_byte_column_of_each_node() {
        let tree = Tree::parse("- [ ] one\n  - [x] two\n");

        assert_eq!(
            tree.nodes.first().map(|node| (node.line, node.column)),
            Some((1, 1))
        );
        assert_eq!(
            tree.nodes.get(1).map(|node| (node.line, node.column)),
            Some((2, 3))
        );
    }

    #[test]
    fn positions_keep_the_file_line_and_byte_column() {
        // The blank lines, the title and the heading all consume file lines, and
        // the block parser only sees the body, so the body's first line is what
        // turns its local numbering back into file numbering.
        let content = "\
# Title

- [ ] before
## Section

  - [ ] after
";
        let positions = Outline::parse(content).positions(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
        );

        assert_eq!(
            positions,
            vec![
                Position {
                    line: 3,
                    column: 1,
                    text: "- [ ] before".to_owned(),
                    age: None,
                },
                Position {
                    line: 6,
                    column: 3,
                    text: "- [ ] after".to_owned(),
                    age: None,
                },
            ]
        );
    }

    #[test]
    fn a_tab_is_one_byte_of_column_even_though_it_nests_four() {
        let positions = Outline::parse("\t- [ ] tabbed\n").positions(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
        );

        // Nesting counts the tab as four display columns; an editor's `%c`
        // counts it as one byte, which is what the location must say.
        assert_eq!(positions.first().map(|position| position.column), Some(2));
    }

    #[test]
    fn positions_print_numbered_tasks_with_their_own_marker() {
        let content = "- [ ] task\n  1. [ ] task1\n";
        let positions = Outline::parse(content).positions(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
        );

        assert_eq!(
            positions,
            vec![
                Position {
                    line: 1,
                    column: 1,
                    text: "- [ ] task".to_owned(),
                    age: None,
                },
                Position {
                    line: 2,
                    column: 3,
                    text: "1. [ ] task1".to_owned(),
                    age: None,
                },
            ]
        );
    }

    #[test]
    fn positions_skip_an_ancestor_that_is_not_the_section_subject() {
        let content = "- [x] Create tests\n  - [ ] Evil path\n";
        let positions = Outline::parse(content).positions(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
        );

        assert_eq!(
            positions,
            vec![Position {
                line: 2,
                column: 3,
                text: "- [ ] Evil path".to_owned(),
                age: None,
            },]
        );
    }

    #[test]
    fn positions_skip_a_closed_subtree_under_an_excluded_closed_task() {
        // `A` is excluded from `FINISHED` because it still has `B` open below
        // it. The renderer does not walk through `A`, so `C` is not printed
        // either; the quickfix view must not list it on its own.
        let content = "- [x] A\n  - [ ] B\n  - [x] C\n";
        let positions =
            Outline::parse(content).positions(SourceKind::Dossier, Section::Finished, Scope::All);

        assert!(positions.is_empty(), "{positions:?}");
    }

    #[test]
    fn entries_have_no_finished_positions() {
        let outline = Outline::parse("- [x] Done\n");

        assert!(
            outline
                .positions(SourceKind::Entry, Section::Finished, Scope::All)
                .is_empty()
        );
        assert_eq!(
            outline
                .positions(SourceKind::Dossier, Section::Finished, Scope::All)
                .len(),
            1
        );
    }

    #[test]
    fn crlf_does_not_shift_a_task_line() {
        let positions = Outline::parse("# Title\r\n\r\n- [ ] one\r\n").positions(
            SourceKind::Dossier,
            Section::Actionable,
            Scope::Actions,
        );

        assert_eq!(positions.first().map(|position| position.line), Some(3));
    }
}
