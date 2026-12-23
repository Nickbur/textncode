//! Two files side by side, both of them edited (spec 18.4): the changes
//! colored, a band between the sides that joins each change to its place on
//! the other side with arrows to carry it across, and both sides scrolled
//! together. Each side is a whole text tab: undo, find, save and the journal of
//! what is not saved come with it.

use super::compare_view::Given;
use super::controls::{chip, icon_button, text_button};
use super::diff_sides::Source;
use super::overlay::Overlay;
use super::picture_tab::is_picture;
use super::tabs::{Content, content_of};
use super::text_tab::TextTab;
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::files::compare::{LEFT, RIGHT};
use crate::files::disk::ReadError;
use crate::files::name_of;
use crate::git::diff::Mark;
use crate::huge::{self, Opened};
use crate::text::editorconfig;
use crate::text::sameness::{Block, Leniency, Lenient, counterpart, lines, patterns, words};
use gpui_kit::component::input::{
    EditorState, Paste, RangeDecoration, RangeDecorationStyle, RopeExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::PathBuf;

/// The width of the band between the sides.
const BAND: f32 = 44.;

pub(crate) struct PairTab {
    pub sides: [Box<TextTab>; 2],
    /// The side with the caret: the keys of an editor go there.
    pub focused: usize,
    pub blocks: Vec<Block>,
    /// The switches of this comparison; the settings give the first ones.
    pub rules: Leniency,
    pub moved: bool,
    /// The side the person works in: the mouse is over it or the keys go to
    /// it. Only its scroll moves the other side. A side that follows can't
    /// lead back: the editor reports a scroll it was given only after the
    /// next layout, so each side would keep pulling the other one back.
    leader: usize,
    /// The scroll of the leading side that the other one follows.
    synced: f64,
    _subscriptions: Vec<Subscription>,
}

impl PairTab {
    pub fn title(&self) -> String {
        let names: Vec<String> = self.sides.iter().map(|side| side.name.clone()).collect();
        names.join(" - ")
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.sides
            .iter()
            .filter_map(|side| side.path.clone())
            .collect()
    }

    /// Both sides, to compare them again somewhere else.
    pub fn given(&self, cx: &App) -> Vec<Given> {
        let sides = self.sides.iter().map(|side| match &side.path {
            Some(path) => Given::Path(path.clone()),
            None => Given::Text {
                name: side.name.clone(),
                text: side.text(cx),
            },
        });
        sides.collect()
    }

    pub fn is_dirty(&self) -> bool {
        self.sides.iter().any(|side| side.dirty)
    }

    pub fn side_of(&self, editor: &Entity<EditorState>) -> Option<usize> {
        self.sides
            .iter()
            .position(|side| side.editor.entity_id() == editor.entity_id())
    }

    /// The lines of a block on a side.
    fn range(block: &Block, side: usize) -> &Range<usize> {
        if side == LEFT { &block.old } else { &block.new }
    }
}

/// The byte where a line begins; past the last line, the end.
fn start_of(text: &str, line: usize) -> usize {
    lines(text).take(line).map(str::len).sum()
}

/// The text of some lines, from their beginning to the end of the last one.
fn slice(text: &str, range: &Range<usize>) -> String {
    lines(text).skip(range.start).take(range.len()).collect()
}

/// What a side looks like after a block of the other side is carried over.
fn carried(
    target: &str,
    into: &Range<usize>,
    source: &str,
    from: &Range<usize>,
) -> (Range<usize>, String) {
    let start = start_of(target, into.start);
    let end = start_of(target, into.end);
    let mut text = slice(source, from);
    // A last line without its end needs one in the middle of a text.
    if !text.is_empty() && !text.ends_with('\n') && end < target.len() {
        text.push('\n');
    }
    // The same for the line the new ones are put after.
    if !text.is_empty() && start == target.len() && !target.is_empty() && !target.ends_with('\n') {
        text.insert(0, '\n');
    }
    (start..end, text)
}

impl Workbench {
    /// Two files, both of them editable, or three in the merge editor.
    /// A preview takes the place of the last one, as with single files.
    pub(super) fn compare_files(
        &mut self,
        sides: Vec<PathBuf>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sides.len() > 2 {
            self.merge_three(sides, None, window, cx);
            return;
        }
        let open = self.tabs().find_map(|tab| match &tab.content {
            Content::Pair(pair) if pair.paths() == sides => Some(tab.id),
            _ => None,
        });
        if let Some(id) = open {
            self.wait_on(id);
            self.show_tab(id, window, cx);
            return;
        }
        let sides = sides.into_iter().map(Given::Path).collect();
        self.compare_two(sides, preview, window, cx);
    }

    /// Two sides, each a file or a text without one.
    pub(super) fn compare_two(
        &mut self,
        sides: Vec<Given>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fallback = config::settings(cx).charset();
        let paths: Vec<Option<PathBuf>> = sides.iter().map(|side| side.path().cloned()).collect();
        let reading = cx.background_spawn(async move {
            paths
                .iter()
                .map(|path| {
                    let path = path.as_ref()?;
                    Some((
                        huge::open(path, None, fallback, false),
                        editorconfig::rules_for(path),
                    ))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.add_pair(sides, read, preview, window, cx)
            });
        })
        .detach();
    }

    fn add_pair(
        &mut self,
        sides: Vec<Given>,
        read: Vec<Option<(Result<Opened, ReadError>, editorconfig::Rules)>>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut texts = Vec::new();
        let paths: Vec<PathBuf> = sides.iter().filter_map(Given::path).cloned().collect();
        let are_files = paths.len() == sides.len();
        for (side, read) in sides.into_iter().zip(read) {
            let (path, (opened, rules)) = match (side, read) {
                (Given::Path(path), Some(read)) => (path, read),
                (Given::Text { name, text }, _) => {
                    // The language is that of the file on the other side.
                    let like = paths.first().cloned();
                    let text = TextTab::copied(name, text, like, window, cx);
                    texts.push(Box::new(text));
                    continue;
                }
                (Given::Path(_), None) => return,
            };
            let path = &path;
            match opened {
                Ok(Opened::Parts { .. }) | Err(ReadError::NotText(_)) if !are_files => {
                    let said = format!("{} is too large or not text", name_of(path));
                    self.notify(said, None, cx);
                    return;
                }
                Ok(opened @ Opened::Whole(_)) => {
                    if let Content::Text(mut text) =
                        content_of(path.clone(), opened, rules, window, cx)
                    {
                        // What is typed into an open tab and not saved is where
                        // the side starts (CV62).
                        if let Some(typed) = self.typed_into(path, cx) {
                            text.editor
                                .update(cx, |editor, cx| editor.replace_all(typed, window, cx));
                            text.look_dirty(cx);
                        }
                        texts.push(text);
                    }
                }
                // Read in parts: compared as git's comparisons are, read only.
                Ok(Opened::Parts { .. }) => {
                    let source = Source::Files {
                        old: paths[LEFT].clone(),
                        new: paths[RIGHT].clone(),
                    };
                    self.show_diff(&name_of(&paths[RIGHT]), None, source, false, window, cx);
                    return;
                }
                Err(ReadError::NotText(_)) if paths.iter().all(|path| is_picture(path)) => {
                    let source = Source::Files {
                        old: paths[LEFT].clone(),
                        new: paths[RIGHT].clone(),
                    };
                    self.show_diff(&name_of(&paths[RIGHT]), None, source, preview, window, cx);
                    return;
                }
                Err(ReadError::NotText(_)) => {
                    self.let_waiting_go();
                    let alike =
                        std::fs::read(&paths[LEFT]).ok() == std::fs::read(&paths[RIGHT]).ok();
                    let said = if alike { "the same" } else { "different" };
                    let names = format!("{} and {}", name_of(&paths[LEFT]), name_of(&paths[RIGHT]));
                    self.notify(format!("{names} are not text; they are {said}"), None, cx);
                    return;
                }
                Err(ReadError::Failed(why)) => {
                    self.let_waiting_go();
                    self.notify(format!("Couldn't read {}: {why}", name_of(path)), None, cx);
                    return;
                }
            }
        }
        let (Some(right), Some(left)) = (texts.pop(), texts.pop()) else {
            return;
        };
        self.open_pair(left, right, preview, window, cx);
    }

    /// The unsaved text of a tab that has the file open.
    fn typed_into(&self, path: &std::path::Path, cx: &App) -> Option<String> {
        self.tabs().find_map(|tab| match &tab.content {
            Content::Text(text) if text.dirty && text.path.as_deref() == Some(path) => {
                Some(text.text(cx))
            }
            _ => None,
        })
    }

    /// Put two texts side by side in a tab of their own.
    pub(super) fn open_pair(
        &mut self,
        left: Box<TextTab>,
        right: Box<TextTab>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let pair = self.new_pair(left, right, window, cx);
        let id = self.add(Content::Pair(Box::new(pair)), preview, window, cx);
        self.compare_pair(id, cx);
        id
    }

    /// The tab of two texts, not shown yet.
    pub(super) fn new_pair(
        &mut self,
        left: Box<TextTab>,
        right: Box<TextTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PairTab {
        let settings = config::settings(cx).clone();
        let mut subscriptions = Vec::new();
        for (side, text) in [(LEFT, &left), (RIGHT, &right)] {
            // A line is a line on both sides only without wrapping.
            text.editor
                .update(cx, |editor, cx| editor.set_soft_wrap(false, window, cx));
            let editor = text.editor.clone();
            subscriptions.push(cx.observe(&editor, move |this, _, cx| this.follow_pair(side, cx)));
        }
        PairTab {
            sides: [left, right],
            focused: LEFT,
            blocks: Vec::new(),
            rules: settings.compare.clone(),
            moved: settings.compare_moved,
            leader: LEFT,
            synced: 0.0,
            _subscriptions: subscriptions,
        }
    }

    fn pair(&self, id: u64) -> Option<&PairTab> {
        match self.tab(id).map(|tab| &tab.content) {
            Some(Content::Pair(pair)) => Some(pair),
            _ => None,
        }
    }

    fn pair_mut(&mut self, id: u64) -> Option<&mut PairTab> {
        match self.tab_mut(id).map(|tab| &mut tab.content) {
            Some(Content::Pair(pair)) => Some(pair),
            _ => None,
        }
    }

    /// The comparison of files in front, by the number of its tab.
    pub(super) fn active_pair(&self) -> Option<u64> {
        let tab = self.active_tab()?;
        matches!(tab.content, Content::Pair(_)).then_some(tab.id)
    }

    /// The tab and the side an editor belongs to.
    pub(super) fn pair_of_editor(&self, editor: &Entity<EditorState>) -> Option<(u64, usize)> {
        self.tabs().find_map(|tab| match &tab.content {
            Content::Pair(pair) => Some((tab.id, pair.side_of(editor)?)),
            _ => None,
        })
    }

    /// A side was typed in, or a change carried into it.
    pub(super) fn pair_changed(
        &mut self,
        id: u64,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tab_mut(id) {
            if let Some(text) = tab.texts_mut().get_mut(side) {
                text.look_dirty(cx);
            }
            // What was typed must not go with the next preview.
            tab.preview &= !tab.is_dirty();
        }
        self.compare_pair(id, cx);
        self.settle(window, cx);
        cx.notify();
    }

    /// The commands are about this side from now on; a tab with one text has
    /// no other.
    pub(super) fn turn_to_side(&mut self, id: u64, side: usize) {
        if let Some(pair) = self.pair_mut(id) {
            pair.focused = side;
        }
    }

    /// The keys go to the side that was clicked into.
    pub(super) fn pair_focused(&mut self, editor: &Entity<EditorState>) {
        let Some((id, side)) = self.pair_of_editor(editor) else {
            return;
        };
        if let Some(pair) = self.pair_mut(id) {
            pair.focused = side;
        }
    }

    /// The editor of one side, as a test scrolls it.
    #[cfg(test)]
    pub(super) fn pair_editor(&self, id: u64, side: usize) -> Option<Entity<EditorState>> {
        self.pair(id).map(|pair| pair.sides[side].editor.clone())
    }

    /// The side the person turned to leads the scroll from now on, from where
    /// it stands.
    fn lead(&mut self, id: u64, side: usize, cx: &mut Context<Self>) {
        let Some(pair) = self.pair_mut(id) else {
            return;
        };
        if pair.leader != side {
            pair.leader = side;
            pair.synced = pair.sides[side].editor.read(cx).scroll_y_f64();
        }
    }

    /// Compare the sides again and color what differs.
    pub(super) fn compare_pair(&mut self, id: u64, cx: &mut Context<Self>) {
        let found = config::settings(cx).compare_patterns.clone();
        let Some(pair) = self.pair_mut(id) else {
            return;
        };
        let lenient = Lenient::new(pair.rules.clone(), &patterns(&found)).or_else(|_| {
            let mut rules = pair.rules.clone();
            rules.patterns = false;
            Lenient::new(rules, &[])
        });
        let Ok(lenient) = lenient else {
            return;
        };
        let texts = [pair.sides[LEFT].text(cx), pair.sides[RIGHT].text(cx)];
        pair.blocks = lenient.changes(&texts[LEFT], &texts[RIGHT], pair.moved);
        let p = palette(cx);
        for side in [LEFT, RIGHT] {
            let gone = if side == LEFT {
                Mark::Deleted
            } else {
                Mark::Added
            };
            let marks = pair
                .blocks
                .iter()
                .map(|block| {
                    let mark = if block.moved.is_some() {
                        Mark::Moved
                    } else {
                        gone
                    };
                    (PairTab::range(block, side).clone(), mark)
                })
                .filter(|(lines, _)| !lines.is_empty())
                .collect();
            pair.sides[side].show_marks(marks, cx);
        }
        // The words that differ inside lines that stand for each other.
        let mut inside: [Vec<RangeDecoration>; 2] = [Vec::new(), Vec::new()];
        for block in pair.blocks.iter().filter(|block| block.moved.is_none()) {
            let (old, new) = (
                slice(&texts[LEFT], &block.old),
                slice(&texts[RIGHT], &block.new),
            );
            let (mut at_old, mut at_new) = (
                start_of(&texts[LEFT], block.old.start),
                start_of(&texts[RIGHT], block.new.start),
            );
            for (old_line, new_line) in lines(&old).zip(lines(&new)) {
                let (changed_old, changed_new) = words(old_line, new_line);
                let paint = |ranges: Vec<Range<usize>>, at: usize, colour: u32| {
                    ranges.into_iter().map(move |range| {
                        RangeDecoration::new(at + range.start..at + range.end)
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(hsla(colour).opacity(0.3))
                    })
                };
                inside[LEFT].extend(paint(changed_old, at_old, p.remove));
                inside[RIGHT].extend(paint(changed_new, at_new, p.add));
                at_old += old_line.len();
                at_new += new_line.len();
            }
        }
        let [left, right] = inside;
        pair.sides[LEFT].words.set(left, cx);
        pair.sides[RIGHT].words.set(right, cx);
        cx.notify();
    }

    /// One side scrolled: the other one follows, line beside line.
    fn follow_pair(&mut self, side: usize, cx: &mut Context<Self>) {
        let Some(id) = self.active_pair() else {
            return;
        };
        let Some(pair) = self.pair_mut(id) else {
            return;
        };
        if side != pair.leader {
            return;
        }
        let editor = pair.sides[side].editor.read(cx);
        let Some(height) = editor
            .line_height()
            .map(|height| f64::from(f32::from(height)))
        else {
            return;
        };
        let scroll = editor.scroll_y_f64();
        if (scroll - pair.synced).abs() < 0.5 {
            return;
        }
        pair.synced = scroll;
        let line = -scroll / height;
        let there = counterpart(&pair.blocks, line, side == LEFT);
        let target = -(there * height);
        let editor = pair.sides[1 - side].editor.clone();
        editor.update(cx, |editor, cx| editor.set_scroll_y_f64(target, cx));
        cx.notify();
    }

    /// Carry a change from one side over its place on the other.
    pub(super) fn carry_block(
        &mut self,
        id: u64,
        block: usize,
        from: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pair) = self.pair(id) else {
            return;
        };
        let Some(change) = pair.blocks.get(block) else {
            return;
        };
        let to = 1 - from;
        let (source, target) = (pair.sides[from].text(cx), pair.sides[to].text(cx));
        let (range, text) = carried(
            &target,
            PairTab::range(change, to),
            &source,
            PairTab::range(change, from),
        );
        let editor = pair.sides[to].editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selected_range(range.clone(), cx);
            editor.replace(text, window, cx);
        });
    }

    /// `Alt+Right` and `Alt+Left`: the change at the caret, or the first one
    /// below it.
    pub(super) fn carry_at_caret(
        &mut self,
        rightward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active_pair() else {
            return;
        };
        let Some(pair) = self.pair(id) else {
            return;
        };
        let side = pair.focused;
        let line = pair.sides[side].editor.read(cx).cursor_position().line as usize;
        let block = pair.blocks.iter().position(|block| {
            let range = PairTab::range(block, side);
            line < range.end.max(range.start + 1)
        });
        if let Some(block) = block {
            let from = if rightward { LEFT } else { RIGHT };
            self.carry_block(id, block, from, window, cx);
        }
    }

    /// Every change to one side: it becomes the other one.
    fn carry_all(&mut self, id: u64, from: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pair) = self.pair(id) else {
            return;
        };
        let text = pair.sides[from].text(cx);
        let editor = pair.sides[1 - from].editor.clone();
        editor.update(cx, |editor, cx| {
            let whole = 0..editor.text().len();
            editor.set_selected_range(whole, cx);
            editor.replace(text, window, cx);
        });
    }

    /// To the next change on the side of the caret.
    pub(super) fn turn_pair(
        &mut self,
        id: u64,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pair) = self.pair(id) else {
            return;
        };
        if pair.blocks.is_empty() {
            self.go_past(forward, window, cx);
            return;
        }
        let side = pair.focused;
        let editor = pair.sides[side].editor.clone();
        let line = editor.read(cx).cursor_position().line as usize;
        let starts: Vec<usize> = pair
            .blocks
            .iter()
            .map(|block| PairTab::range(block, side).start)
            .collect();
        let further = if forward {
            starts.iter().find(|start| **start > line)
        } else {
            starts.iter().rev().find(|start| **start < line)
        };
        // The caret of a fresh comparison stands at the top, where the first
        // change can be.
        let is_past = further.is_none();
        let around = if forward {
            starts.first()
        } else {
            starts.last()
        };
        let Some(next) = further.or(around).copied() else {
            return;
        };
        if is_past && self.go_past(forward, window, cx) {
            return;
        }
        // The caret goes to the change on its side, which takes the other
        // side along.
        self.lead(id, side, cx);
        let offset = editor.read(cx).text().line_start_offset(next);
        editor.update(cx, |editor, cx| {
            editor.set_selected_range(offset..offset, cx)
        });
        super::editing::show_caret(&editor, window, cx);
    }

    fn save_pair_patch(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pair) = self.pair(id) else {
            return;
        };
        // Each side as it is written to its file: its line endings and its
        // encoding, so that the patch fits the files.
        let bytes = |side: &TextTab| {
            let text = side.text(cx);
            crate::text::encoding::encode(&text, side.format).unwrap_or_else(|_| text.into_bytes())
        };
        let (old, new) = (bytes(&pair.sides[LEFT]), bytes(&pair.sides[RIGHT]));
        let name = pair.sides[RIGHT].name.clone();
        let patch = crate::git::diff::patch_bytes(&name, Some(&old), Some(&new), 3);
        let folder = pair.sides[LEFT]
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .map(std::path::Path::to_path_buf);
        self.save_patch(patch, folder, None, window, cx);
    }

    /// `Save both`: what is not saved on either side.
    pub(super) fn save_pair(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        for side in [LEFT, RIGHT] {
            let dirty = self.pair(id).is_some_and(|pair| pair.sides[side].dirty);
            if !dirty {
                continue;
            }
            let back = self.pair(id).map(|pair| pair.focused);
            if let Some(pair) = self.pair_mut(id) {
                pair.focused = side;
            }
            self.save_tab(id, window, cx);
            if let (Some(pair), Some(back)) = (self.pair_mut(id), back) {
                pair.focused = back;
            }
        }
    }

    pub(super) fn pair_view(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(pair) = self.pair(id) else {
            return div();
        };
        let p = palette(cx);
        let heads = [LEFT, RIGHT].map(|side| {
            let text = &pair.sides[side];
            text.path
                .as_deref()
                .map_or_else(
                    || {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(u(10.))
                            .truncate()
                            .debug_selector(move || format!("pair.copy.{side}"))
                            .child(text.name.clone())
                    },
                    |path| super::compare_view::side_heading(path, false, cx),
                )
                .when(text.dirty, |head| {
                    head.child(
                        div()
                            .flex_none()
                            .text_color(hsla(p.change))
                            .child("unsaved"),
                    )
                })
        });
        let sides = [LEFT, RIGHT].map(|side| {
            let text = &pair.sides[side];
            let pasted_into = text.editor.clone();
            let (margin, notes) = self.note_marks(id, side, 0., cx).unzip();
            div()
                .when_some(margin, |code, margin| code.pl(u(margin)))
                .key_context("Code")
                .debug_selector(move || format!("pair.side.{side}"))
                .capture_action(move |_: &Paste, window, cx| {
                    super::editing::paste_plain(&pasted_into, window, cx);
                })
                .on_mouse_move(cx.listener(move |this, _, _, cx| this.lead(id, side, cx)))
                .capture_key_down(cx.listener(move |this, _, _, cx| this.lead(id, side, cx)))
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .child(self.code_editor(text, cx))
                .children(notes)
                .child(Overlay {
                    editor: text.editor.clone(),
                    layer: text.layer.clone(),
                    sheet: text.sheet.clone(),
                    width: text.width,
                    author: None,
                })
        });
        let [left, right] = sides;
        let troubles = [LEFT, RIGHT].map(|side| {
            let text = &pair.sides[side];
            self.trouble_view(id, side, text.trouble.as_ref(), text.format.charset, cx)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context("Compare")
            .child(self.pair_head(id, window, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(u(24.))
                    .items_center()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .children(heads),
            )
            .children(troubles.into_iter().flatten())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(left)
                    .child(self.band(id, cx))
                    .child(right),
            )
    }

    fn pair_head(&self, id: u64, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(pair) = self.pair(id) else {
            return div();
        };
        let p = palette(cx);
        let count = pair.blocks.len();
        let said = match count {
            0 => "No differences".to_string(),
            1 => "1 change".to_string(),
            count => format!("{count} changes"),
        };
        let rules = pair.rules.clone();
        let switch = |name: &'static str,
                      label: &'static str,
                      tip: &'static str,
                      on: bool,
                      change: fn(&mut PairTab)| {
            chip(name, label, tip, on, cx).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(pair) = this.pair_mut(id) {
                    change(pair);
                }
                this.compare_pair(id, cx);
            }))
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .px(u(12.))
            .py(u(6.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .debug_selector(|| "pair.count".into())
                    .mr(u(6.))
                    .text_color(hsla(p.muted))
                    .child(said),
            )
            .child(switch(
                "pair.endings",
                "line endings",
                "Line endings and encoding are no difference",
                rules.endings,
                |pair| pair.rules.endings = !pair.rules.endings,
            ))
            .child(switch(
                "pair.spaces",
                "spaces",
                "How many spaces and tabs is no difference",
                rules.spaces,
                |pair| pair.rules.spaces = !pair.rules.spaces,
            ))
            .child(switch(
                "pair.blank",
                "blank lines",
                "Blank lines are no difference",
                rules.blank,
                |pair| pair.rules.blank = !pair.rules.blank,
            ))
            .child(switch(
                "pair.case",
                "case",
                "Hello and hello are the same",
                rules.case,
                |pair| pair.rules.case = !pair.rules.case,
            ))
            .child(switch(
                "pair.patterns",
                "patterns",
                "Lines that match a pattern of the settings are no difference",
                rules.patterns,
                |pair| pair.rules.patterns = !pair.rules.patterns,
            ))
            .child(switch(
                "pair.moved",
                "moved",
                "Blocks that only moved have a color of their own",
                pair.moved,
                |pair| pair.moved = !pair.moved,
            ))
            .child(div().flex_1())
            .children(self.review_marks(cx))
            .child(text_button("All to the right", cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.carry_all(id, LEFT, window, cx);
                },
            )))
            .child(text_button("All to the left", cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.carry_all(id, RIGHT, window, cx);
                },
            )))
            .child(text_button("Save as patch", cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.save_pair_patch(id, window, cx);
                },
            )))
            .child(
                text_button("Save both", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.save_pair(id, window, cx)),
                ),
            )
            .child(
                icon_button("pair.previous", "up", "Previous difference", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.turn_pair(id, false, window, cx)),
                ),
            )
            .child(
                icon_button("pair.next", "down", "Next difference", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.turn_pair(id, true, window, cx)),
                ),
            )
    }

    /// The band between the sides: each change joined to its place on the
    /// other side, with the arrows that carry it.
    fn band(&self, id: u64, cx: &mut Context<Self>) -> Div {
        let Some(pair) = self.pair(id) else {
            return div();
        };
        let p = palette(cx);
        let scroll =
            [LEFT, RIGHT].map(|side| pair.sides[side].editor.read(cx).scroll_y_f64() as f32);
        let height = pair.sides[LEFT]
            .editor
            .read(cx)
            .line_height()
            .map_or(20., f32::from);
        let shapes: Vec<(Range<usize>, Range<usize>, bool)> = pair
            .blocks
            .iter()
            .map(|block| (block.old.clone(), block.new.clone(), block.moved.is_some()))
            .collect();
        let y = move |line: usize, side: usize| line as f32 * height + scroll[side];
        let drawing = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                for (old, new, moved) in &shapes {
                    let top = bounds.top();
                    let (lt, lb) = (
                        top + px(y(old.start, LEFT)),
                        top + px(y(old.end, LEFT).max(y(old.start, LEFT) + 2.)),
                    );
                    let (rt, rb) = (
                        top + px(y(new.start, RIGHT)),
                        top + px(y(new.end, RIGHT).max(y(new.start, RIGHT) + 2.)),
                    );
                    if lb < bounds.top() && rb < bounds.top()
                        || lt > bounds.bottom() && rt > bounds.bottom()
                    {
                        continue;
                    }
                    let mut path = PathBuilder::fill();
                    path.move_to(point(bounds.left(), lt));
                    path.line_to(point(bounds.right(), rt));
                    path.line_to(point(bounds.right(), rb));
                    path.line_to(point(bounds.left(), lb));
                    path.close();
                    let colour = if *moved {
                        hsla(p.accent)
                    } else {
                        hsla(p.change)
                    };
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour.opacity(0.18));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let arrows = pair.blocks.iter().enumerate().flat_map(|(index, block)| {
            let left = y(block.old.start, LEFT);
            let right = y(block.new.start, RIGHT);
            [
                (
                    format!("pair.right.{index}"),
                    "chevron-right",
                    "Carry it to the right",
                    LEFT,
                    left,
                    0.,
                ),
                (
                    format!("pair.left.{index}"),
                    "chevron-left",
                    "Carry it to the left",
                    RIGHT,
                    right,
                    BAND - 20.,
                ),
            ]
            .into_iter()
            .map(move |(name, icon, tip, from, at, x)| (index, name, icon, tip, from, at, x))
        });
        let buttons: Vec<_> = arrows
            .filter(|(.., at, _)| *at >= 0.)
            .map(|(index, name, icon, tip, from, at, x)| {
                div().absolute().left(px(x)).top(px(at)).child(
                    icon_button(name, icon, tip, cx)
                        .size(u(20.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.carry_block(id, index, from, window, cx);
                        })),
                )
            })
            .collect();
        div()
            .w(px(BAND))
            .flex_none()
            .h_full()
            .relative()
            .overflow_hidden()
            .border_x_1()
            .border_color(hsla(p.line))
            .child(drawing)
            .children(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_change_is_carried_over_its_place() {
        let left = "a\nB\nc\n";
        let right = "a\nb\nc\n";
        assert_eq!(
            carried(right, &(1..2), left, &(1..2)),
            (2..4, "B\n".to_string())
        );
        // Lines only on the left go in before the line of their place.
        assert_eq!(
            carried("a\nc\n", &(1..1), left, &(1..2)),
            (2..2, "B\n".to_string())
        );
        // Lines only on the right go away.
        assert_eq!(
            carried(right, &(1..2), left, &(1..1)),
            (2..4, String::new())
        );
        // A last line without its end gets one inside a text.
        assert_eq!(
            carried("x\ny\n", &(0..1), "q", &(0..1)),
            (0..2, "q\n".to_string())
        );
        assert_eq!(carried("x", &(0..1), "q", &(0..1)), (0..1, "q".to_string()));
        // Lines after a last line without its end don't stick to it.
        assert_eq!(
            carried("a\nb", &(2..2), "a\nb\nc\n", &(2..3)),
            (3..3, "\nc\n".to_string())
        );
        assert_eq!(start_of("ab\ncd", 9), 5);
    }
}
