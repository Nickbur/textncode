//! Two branches beside each other (spec 8.9): the files that differ as a tree
//! on the left, and the comparison of the chosen one on the right. Nothing is
//! checked out for it.

use super::controls::{chip, drawing, hint, icon_button};
use super::diff_sides::Source;
use super::diff_tab::DiffTab;
use super::history::{counts, empty};
use super::palette::Offer;
use super::reviewing::Stop;
use super::tabs::Content;
use super::theme::{CONTROL, hsla, palette, tabular_numbers, u};
use super::{Drag, Workbench, config};
use crate::files::folders::{Node, Place, tree};
use crate::git::log::{self, Between, Touched};
use crate::session::Branches;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub(crate) struct BetweenTab {
    pub root: PathBuf,
    pub branches: Branches,
    pub files: Vec<Touched>,
    /// Their names from the top of the tree to its bottom.
    pub order: Vec<String>,
    /// Those that are as they were viewed.
    pub viewed: HashSet<String>,
    /// The commits that are compared, and how many only the second one has.
    found: Option<(String, String, usize)>,
    pub wrong: Option<String>,
    /// The chosen file.
    pub diff: Option<Box<DiffTab>>,
    /// A newer reading takes the place of a slow one.
    reading: u64,
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    pub width: f32,
}

impl BetweenTab {
    pub fn new(branches: Branches, cx: &mut App) -> BetweenTab {
        BetweenTab {
            root: branches.root.clone(),
            branches,
            files: Vec::new(),
            order: Vec::new(),
            viewed: HashSet::new(),
            found: None,
            wrong: None,
            diff: None,
            reading: 0,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            width: 340.,
        }
    }

    pub fn title(&self) -> String {
        format!("{} against {}", self.branches.to, self.branches.from)
    }

    /// Whether git has answered.
    #[cfg(test)]
    pub fn is_read(&self) -> bool {
        self.found.is_some() || self.wrong.is_some()
    }
}

impl Workbench {
    /// Compare two branches of the current repository in a tab.
    pub(super) fn compare_branches(
        &mut self,
        branches: Branches,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tabs().find_map(|tab| match &tab.content {
            Content::Between(between) if between.branches == branches => Some(tab.id),
            _ => None,
        });
        if let Some(id) = open {
            self.show_tab(id, window, cx);
            return;
        }
        let tab = BetweenTab::new(branches, cx);
        let id = self.add(Content::Between(Box::new(tab)), false, window, cx);
        self.read_between(id, cx);
    }

    /// The branch one is on against another one.
    pub(super) fn compare_with_branch(
        &mut self,
        from: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(to) = self.status().map(crate::git::status::Status::head) else {
            return;
        };
        let branches = Branches {
            root: self.root(),
            from,
            to,
            since: true,
        };
        self.compare_branches(branches, window, cx);
    }

    pub(super) fn between(&self, id: u64) -> Option<&BetweenTab> {
        match self.tab(id).map(|tab| &tab.content) {
            Some(Content::Between(between)) => Some(between),
            _ => None,
        }
    }

    fn between_mut(&mut self, id: u64) -> Option<&mut BetweenTab> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Between(between)) => Some(between),
            _ => None,
        }
    }

    pub(super) fn active_between(&self) -> Option<u64> {
        let tab = self.active_tab()?;
        matches!(tab.content, Content::Between(_)).then_some(tab.id)
    }

    /// Ask git what differs. The chosen file stays when it still does.
    pub(super) fn read_between(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.between_mut(id) else {
            return;
        };
        tab.reading += 1;
        let (number, branches) = (tab.reading, tab.branches.clone());
        let Some(git) = self
            .repository_at(&branches.root)
            .map(|repository| repository.git.clone())
        else {
            return;
        };
        let reading = cx.background_spawn(async move {
            log::between(&git, &branches.from, &branches.to, branches.since)
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.between_mut(id).filter(|tab| tab.reading == number) else {
                    return;
                };
                match read {
                    Ok(found) => this.show_between(id, found, cx),
                    Err(error) => {
                        tab.wrong = Some(error.summary().to_string());
                        tab.files.clear();
                        tab.order.clear();
                        tab.diff = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_between(&mut self, id: u64, found: Between, cx: &mut Context<Self>) {
        let Some(tab) = self.between_mut(id) else {
            return;
        };
        let commits = (found.from, found.to, found.commits);
        if tab.found.as_ref() == Some(&commits) {
            return;
        }
        tab.wrong = None;
        tab.found = Some(commits);
        tab.files = found.files;
        let shown = tab.diff.as_ref().map(|diff| diff.name.clone());
        let root = tab.root.clone();
        self.mark_between(&root);
        self.order_between(id, cx);
        let Some(tab) = self.between_mut(id) else {
            return;
        };
        let next = shown
            .filter(|name| tab.order.contains(name))
            .or_else(|| tab.order.first().cloned());
        match next {
            Some(name) => self.choose_between(id, &name, cx),
            None => tab.diff = None,
        }
    }

    /// Put the names in the order of the tree, which the settings decide.
    pub(super) fn order_between(&mut self, id: u64, cx: &App) {
        let nesting = super::project::nesting(config::settings(cx));
        if let Some(tab) = self.between_mut(id) {
            let names: Vec<&str> = tab.files.iter().map(|file| file.name.as_str()).collect();
            let files = tree(&names, &nesting, |_| true).into_iter();
            tab.order = files
                .filter_map(|node| match node {
                    Node::File { index, .. } => Some(names[index].to_string()),
                    Node::Folder { .. } => None,
                })
                .collect();
        }
    }

    /// Look again which files of the comparisons of a repository are viewed.
    pub(super) fn mark_between(&mut self, root: &Path) {
        let Some(repository) = self.repository_at(root) else {
            return;
        };
        let marks = repository.reviewed.marks.clone();
        for tab in self.tabs_mut() {
            if let Content::Between(between) = &mut tab.content
                && between.root == root
            {
                let files = between.files.iter();
                between.viewed = files
                    .filter(|file| marks.has(&file.name, &file.contents))
                    .map(|file| file.name.clone())
                    .collect();
            }
        }
    }

    /// Show the comparison of one file, the way the last one was shown.
    pub(super) fn choose_between(&mut self, id: u64, name: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.between_mut(id) else {
            return;
        };
        let (Some((from, to, _)), Some(file)) = (
            tab.found.clone(),
            tab.files.iter().find(|file| file.name == name).cloned(),
        ) else {
            return;
        };
        let shape = tab.diff.as_ref().map(|diff| diff.shape());
        let root = tab.root.clone();
        let source = Source::Commits { from, to };
        let diff = DiffTab::new(root, file.name.clone(), file.old_name, source, cx);
        let Some(tab) = self.between_mut(id) else {
            return;
        };
        tab.diff = Some(Box::new(diff));
        self.look_like(id, shape, false, cx);
        self.read_diff(id, cx);
        self.reveal_between(id, name, cx);
        cx.notify();
    }

    /// Bring the row of a file into sight, with the folders above it open.
    fn reveal_between(&mut self, id: u64, name: &str, cx: &App) {
        for (at, _) in name.match_indices('/') {
            self.turned_commits.remove(&name[..at]);
        }
        let rows = self.rows_between(id, cx);
        if let Some(tab) = self.between(id) {
            let row = rows.iter().position(
                |row| matches!(row, Node::File { index, .. } if tab.files[*index].name == name),
            );
            if let Some(row) = row {
                tab.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
        }
    }

    pub(super) fn step_between(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(id) = self.active_between() else {
            return;
        };
        let Some(tab) = self.between(id) else {
            return;
        };
        let shown = tab.diff.as_ref().map(|diff| diff.name.as_str());
        let at = tab
            .order
            .iter()
            .position(|name| Some(name.as_str()) == shown);
        let next = match (at, down) {
            (Some(at), true) => tab.order.get(at + 1),
            (Some(at), false) => at.checked_sub(1).and_then(|at| tab.order.get(at)),
            (None, _) => tab.order.first(),
        };
        if let Some(name) = next.cloned() {
            self.choose_between(id, &name, cx);
        }
    }

    /// Other branches in the same tab.
    pub(super) fn turn_between(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut Branches),
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.between_mut(id) {
            change(&mut tab.branches);
            tab.found = None;
            tab.wrong = None;
        }
        self.read_between(id, cx);
        cx.notify();
    }

    pub(super) fn swap_between(&mut self, id: u64, cx: &mut Context<Self>) {
        let swap = |branches: &mut Branches| {
            std::mem::swap(&mut branches.from, &mut branches.to);
        };
        self.turn_between(id, swap, cx);
    }

    // Drawing

    fn rows_between(&self, id: u64, cx: &App) -> Vec<Node> {
        let Some(tab) = self.between(id) else {
            return Vec::new();
        };
        let names: Vec<&str> = tab.files.iter().map(|file| file.name.as_str()).collect();
        let nesting = super::project::nesting(config::settings(cx));
        tree(&names, &nesting, |place| match place {
            Place::Folder(path) => !self.turned_commits.contains(path),
            Place::File(name) => self.turned_commits.contains(name),
        })
    }

    pub(super) fn between_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self.rows_between(id, cx).len();
        let Some(tab) = self.between(id) else {
            return div();
        };
        let p = palette(cx);
        let said = match &tab.wrong {
            Some(wrong) => Some(wrong.clone()),
            None if tab.found.is_some() && tab.files.is_empty() => Some(if tab.branches.since {
                format!(
                    "{} has nothing that {} lacks",
                    tab.branches.to, tab.branches.from
                )
            } else {
                "No differences".into()
            }),
            None => None,
        };
        let list = uniform_list(
            ("between", id),
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let mut rows = this.rows_between(id, cx);
                rows.truncate(range.end);
                let rows = rows.into_iter().skip(range.start);
                rows.map(|row| this.between_row(id, row, cx)).collect()
            }),
        )
        .track_scroll(&tab.scroll)
        .size_full();
        let left = div()
            .w(u(tab.width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .child(self.between_head(id, tab, cx))
            .child(
                div()
                    .id("between-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .pt(u(4.))
                    .child(list)
                    .vertical_scrollbar(&tab.scroll),
            );
        let edge = div()
            .w(px(1.))
            .h_full()
            .flex_none()
            .bg(hsla(p.line))
            .child(self.grip("between-grip", false, Drag::Versions, cx));
        let focus = tab.focus.clone();
        let has_file = tab.diff.is_some();
        let right = div().flex_1().min_w_0().h_full().flex().flex_col();
        let right = match said {
            Some(said) => right.child(empty(said, cx)),
            None if has_file => right.child(self.diff_view(id, window, cx)),
            None => right,
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_between(true, cx),
                    "up" => this.step_between(false, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(left)
            .child(edge)
            .child(right)
    }

    /// The branches, what is compared, and how much of it there is.
    fn between_head(&self, id: u64, tab: &BetweenTab, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let branch = |name: &str, selector: &'static str, tip: &'static str, offer: Offer| {
            div()
                .id(selector)
                .debug_selector(move || selector.into())
                .h(u(26.))
                .px(u(8.))
                .flex()
                .min_w_0()
                .items_center()
                .gap(u(5.))
                .rounded(CONTROL)
                .border_1()
                .border_color(hsla(p.input))
                .hover(move |style| style.bg(p.hover()))
                .cursor_pointer()
                .tooltip(hint(tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(root) = this.between(id).map(|tab| tab.root.clone()) {
                        this.aim_at(&root, cx);
                    }
                    this.offer(offer, window, cx);
                }))
                .child(drawing("branch", 13., hsla(p.muted)))
                .child(div().min_w_0().truncate().child(name.to_string()))
        };
        let since = tab.branches.since;
        let kinds = [
            (
                "between.since",
                "what it added",
                "Only what the first branch did since the two parted, as a pull request shows it",
                true,
            ),
            (
                "between.whole",
                "all differences",
                "Everything that is not the same on both branches",
                false,
            ),
        ]
        .map(|(selector, label, tip, wanted)| {
            chip(selector, label, tip, since == wanted, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.turn_between(id, |branches| branches.since = wanted, cx);
                },
            ))
        });
        let (added, removed) = tab
            .files
            .iter()
            .filter_map(|file| file.lines)
            .fold((0, 0), |sum, lines| (sum.0 + lines.0, sum.1 + lines.1));
        let number = |count: usize, one: &str, many: &str| {
            format!("{count} {}", if count == 1 { one } else { many })
        };
        let viewed = tab.viewed.len();
        let said = tab.found.as_ref().map(|(_, _, commits)| {
            let files = number(tab.files.len(), "file", "files");
            let mut said = format!("{files}, {}", number(*commits, "commit", "commits"));
            if viewed > 0 {
                said.push_str(&format!(", {viewed} viewed"));
            }
            said
        });
        // The files on the disk are not in a commit yet, and so not in here.
        let status = self
            .repository_at(&tab.root)
            .and_then(|repository| repository.status.as_ref());
        let leaves_out = status.is_some_and(|status| {
            status.branch.as_ref() == Some(&tab.branches.to) && !status.is_clean()
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(u(8.))
            .p(u(10.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(branch(
                        &tab.branches.to,
                        "between.to",
                        "The branch that is looked at",
                        Offer::BetweenTo(id),
                    ))
                    .child(div().flex_none().text_color(hsla(p.muted)).child("against"))
                    .child(branch(
                        &tab.branches.from,
                        "between.from",
                        "The branch it is compared with",
                        Offer::BetweenFrom(id),
                    ))
                    .child(div().flex_1())
                    .child(
                        icon_button("between.swap", "sync", "Swap the branches", cx)
                            .on_click(cx.listener(move |this, _, _, cx| this.swap_between(id, cx))),
                    ),
            )
            .child(div().flex().flex_wrap().gap(u(6.)).children(kinds))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .h(u(16.))
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .children(
                        said.map(|said| {
                            div().debug_selector(|| "between.count".into()).child(said)
                        }),
                    )
                    .when(!tab.files.is_empty(), |row| {
                        row.child(div().flex_1())
                            .child(counts((added, removed), cx))
                    }),
            )
            .when(leaves_out, |head| {
                head.child(
                    div()
                        .debug_selector(|| "between.uncommitted".into())
                        .text_size(u(11.))
                        .text_color(hsla(p.muted))
                        .child("Changes that are not committed are not in it"),
                )
            })
    }

    fn between_row(&self, id: u64, row: Node, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = self.between(id) else {
            return div().into_any_element();
        };
        match row {
            Node::Folder {
                path,
                label,
                depth,
                open,
            } => self
                .committed_folder(path, label, depth, open, cx)
                .into_any_element(),
            Node::File { index, depth, open } => {
                let file = &tab.files[index];
                let on = tab.diff.as_ref().is_some_and(|diff| diff.name == file.name);
                let stop = Stop::Between {
                    tab: id,
                    name: file.name.clone(),
                };
                let viewed = self.is_viewed(&stop);
                let choose =
                    move |this: &mut Self, file: &Touched, _: bool, cx: &mut Context<Self>| {
                        let root = this.between(id).map(|tab| tab.root.clone());
                        if let Some(root) = root {
                            this.aim_at(&root, cx);
                        }
                        this.choose_between(id, &file.name, cx);
                    };
                let mark = Some((stop, viewed));
                self.committed_file(file, (depth, open), on, (None, mark), choose, cx)
                    .into_any_element()
            }
        }
    }
}
