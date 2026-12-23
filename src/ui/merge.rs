//! The merge editor (spec 9.2): both sides above, with the common ancestor
//! between them when asked for, the result below. The result is the file with
//! its markers, an editor like any other; the buttons take a side for the
//! conflict they stand at.

use super::act::Act;
use super::controls::{button, chip, drawing, icon_button, inactive, main_button};
use super::dialogs::{Dialog, Question};
use super::tabs::Content;
use super::text_tab::Tints;
use super::theme::{hsla, mono, palette, tabular_numbers, u};
use super::{Workbench, config, editing};
use crate::files::disk::{self, Stamp};
use crate::git::diff::{self, Mark};
use crate::text::encoding::{self, Charset, Format};
use crate::text::language::{self, Language};
use crate::text::lines;
use gpui_kit::component::input::{
    Editor, EditorState, GutterStyle, InputEvent, RopeExt as _, TabSize,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A part of the file both sides changed, by its lines from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conflict {
    /// From the first marker to the line behind the last.
    pub lines: Range<usize>,
    pub ours: Range<usize>,
    pub theirs: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Take {
    Ours,
    Theirs,
    Both,
}

/// The conflicts left in a text with git's markers, with or without the
/// ancestor's part.
pub(crate) fn conflicts(text: &str) -> Vec<Conflict> {
    let mut found = Vec::new();
    let mut start = None;
    let mut base = None;
    let mut middle = None;
    for (index, line) in text.lines().enumerate() {
        let is = |mark: &str| {
            line.strip_prefix(mark)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        };
        if is("<<<<<<<") {
            (start, base, middle) = (Some(index), None, None);
        } else if is("|||||||") && start.is_some() {
            base = Some(index);
        } else if is("=======") && start.is_some() && middle.is_none() {
            middle = Some(index);
        } else if is(">>>>>>>")
            && let (Some(first), Some(between)) = (start, middle)
        {
            found.push(Conflict {
                lines: first..index + 1,
                ours: first + 1..base.unwrap_or(between),
                theirs: between + 1..index,
            });
            (start, base, middle) = (None, None, None);
        }
    }
    found
}

/// What stands in place of a conflict after taking a side.
pub(crate) fn taken(text: &str, conflict: &Conflict, take: Take) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let part = |range: &Range<usize>| lines[range.clone()].concat();
    match take {
        Take::Ours => part(&conflict.ours),
        Take::Theirs => part(&conflict.theirs),
        Take::Both => part(&conflict.ours) + &part(&conflict.theirs),
    }
}

pub(crate) struct MergeTab {
    pub root: PathBuf,
    pub name: String,
    format: Format,
    ours: Entity<EditorState>,
    base: Entity<EditorState>,
    theirs: Entity<EditorState>,
    pub result: Entity<EditorState>,
    pub language: &'static Language,
    pub width: usize,
    result_tints: Tints,
    show_base: bool,
    pub conflicts: Vec<Conflict>,
    pub current: usize,
    pub dirty: bool,
    /// The name of a branch for "theirs".
    incoming: String,
    /// Three files compared outside git (spec 18.5): where the result goes,
    /// and the names of the left, the right and the base.
    pub target: Option<(PathBuf, [String; 3])>,
    /// The file the result goes to, as it was when it was read or written.
    stamp: Option<Stamp>,
    _subscriptions: Vec<Subscription>,
}

impl MergeTab {
    /// Where the result goes.
    fn path(&self) -> PathBuf {
        match &self.target {
            Some((target, _)) => target.clone(),
            None => super::project::under(&self.root, &self.name),
        }
    }
}

/// The three versions git keeps in the index during a merge.
struct Versions {
    base: String,
    ours: String,
    theirs: String,
    file: encoding::Decoded,
}

/// The text of a file, if it can be written back as it was. git puts no
/// markers into a picture, and saving one as a text would break it.
fn whole_text(bytes: &[u8]) -> Option<encoding::Decoded> {
    if encoding::is_binary(bytes) {
        return None;
    }
    Some(encoding::decode(bytes, Charset::UTF8)).filter(|file| !file.lossy)
}

impl Workbench {
    pub(super) fn open_merge(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root();
        let known = self.tabs().find_map(|tab| match &tab.content {
            Content::Merge(merge) if merge.root == root && merge.name == name => Some(tab.id),
            _ => None,
        });
        if let Some(id) = known {
            self.show_tab(id, window, cx);
            return;
        }
        let (Some(git), Some(path)) = (self.repository().cloned(), self.path_in_repository(name))
        else {
            return;
        };
        let name = name.to_string();
        let reading = cx.background_spawn({
            let name = name.clone();
            async move {
                let Ok(bytes) = std::fs::read(&path) else {
                    // Deleted on one side: there is no file to merge into.
                    return Err("One side deleted this file: choose Ours or Theirs in the list");
                };
                let Some(file) = whole_text(&bytes) else {
                    return Err("Not a text file: choose Ours or Theirs in the list");
                };
                let version = |stage: &str| {
                    git.file_at(stage, &name)
                        .map(|bytes| encoding::decode_as(&bytes, file.format.charset, false).text)
                        .unwrap_or_default()
                };
                Ok(Versions {
                    base: version(":1"),
                    ours: version(":2"),
                    theirs: version(":3"),
                    file,
                })
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let versions = reading.await;
            let _ = this.update_in(cx, |this, window, cx| match versions {
                Ok(versions) => this.add_merge(name, versions, None, window, cx),
                Err(why) => this.notify(why, None, cx),
            });
        })
        .detach();
    }

    /// Three files: the left and the right against the base, the result
    /// written to `result`, or to the left file.
    pub(super) fn merge_three(
        &mut self,
        sides: Vec<PathBuf>,
        result: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [left, right, base] = <[PathBuf; 3]>::try_from(sides).unwrap_or_default();
        let target = result.unwrap_or_else(|| left.clone());
        let names = [&left, &right, &base].map(|path| crate::files::name_of(path));
        let reading = cx.background_spawn({
            let names = names.clone();
            async move {
                let read = |path: &Path| -> Result<encoding::Decoded, &'static str> {
                    let bytes =
                        std::fs::read(path).map_err(|_| "One of the three files can't be read")?;
                    whole_text(&bytes).ok_or("One of the three files is not a text file")
                };
                let (left, right, base) = (read(&left)?, read(&right)?, read(&base)?);
                let (text, _) = crate::text::three::merged(
                    &base.text,
                    &left.text,
                    &right.text,
                    &crate::text::three::Names {
                        left: &names[0],
                        base: &names[2],
                        right: &names[1],
                    },
                );
                let format = left.format;
                Ok::<_, &'static str>(Versions {
                    base: base.text,
                    ours: left.text,
                    theirs: right.text,
                    file: encoding::Decoded {
                        text,
                        format,
                        lossy: false,
                    },
                })
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let versions = reading.await;
            let _ = this.update_in(cx, |this, window, cx| match versions {
                Ok(versions) => {
                    let name = crate::files::name_of(&target);
                    this.add_merge(name, versions, Some((target, names)), window, cx);
                }
                Err(why) => {
                    this.let_waiting_go();
                    this.notify(why, None, cx);
                }
            });
        })
        .detach();
    }

    fn add_merge(
        &mut self,
        name: String,
        versions: Versions,
        target: Option<(PathBuf, [String; 3])>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = config::settings(cx).clone();
        let language = language::of(
            Some(Path::new(&name)),
            &versions.file.text,
            &settings.file_types,
        );
        let grammar = language.id;
        let (spaces, width) = lines::detect_indent(&versions.file.text)
            .unwrap_or((settings.spaces, settings.tab_width));
        let editor = |text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            let tints = Tints::default();
            let state = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(grammar)
                    .tab_size(TabSize {
                        tab_size: width,
                        hard_tabs: !spaces,
                    })
                    .soft_wrap(settings.word_wrap)
                    .searchable(false)
                    .default_value(text)
            });
            state.update(cx, |state, cx| {
                state.set_highlighter_factory(
                    super::paint::factory(language, super::paint::sheet()),
                    cx,
                );
                state.create_line_decorations_collection(Rc::new(tints.clone()), cx);
            });
            (state, tints)
        };
        let (ours, ours_tints) = editor(&versions.ours, window, cx);
        let (base, _) = editor(&versions.base, window, cx);
        let (theirs, theirs_tints) = editor(&versions.theirs, window, cx);
        let (result, result_tints) = editor(&versions.file.text, window, cx);
        ours_tints.set(added_marks(&versions.base, &versions.ours));
        theirs_tints.set(added_marks(&versions.base, &versions.theirs));
        let typed = cx.subscribe(&result, |this, editor, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.merge_changed(&editor, cx);
            }
        });
        // "Merge branch 'feature/lanes'" names the other side.
        let incoming = self
            .repository()
            .and_then(|git| git.prepared_message())
            .and_then(|message| message.split('\'').nth(1).map(str::to_string))
            .unwrap_or_else(|| "the other side".into());
        let mut tab = MergeTab {
            root: self.root(),
            name,
            format: versions.file.format,
            ours,
            base,
            theirs,
            result,
            language,
            width,
            result_tints,
            show_base: false,
            conflicts: Vec::new(),
            current: 0,
            dirty: false,
            incoming,
            target,
            stamp: None,
            _subscriptions: vec![typed],
        };
        tab.stamp = Stamp::of(&tab.path());
        tab.count(&versions.file.text);
        self.add(Content::Merge(Box::new(tab)), false, window, cx);
        self.show_conflict(window, cx);
    }

    fn merge_changed(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let text = editor.read(cx).text().to_string();
        for tab in self.tabs_mut() {
            if let Content::Merge(merge) = &mut tab.content
                && merge.result.entity_id() == editor.entity_id()
            {
                merge.dirty = true;
                merge.count(&text);
            }
        }
        cx.notify();
    }

    fn active_merge(&mut self) -> Option<(u64, &mut MergeTab)> {
        let tab = self.active_tab_mut()?;
        match &mut tab.content {
            Content::Merge(merge) => Some((tab.id, merge)),
            _ => None,
        }
    }

    pub(super) fn turn_conflict(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, merge)) = self.active_merge() else {
            return;
        };
        let count = merge.conflicts.len();
        if count > 0 {
            let step = if forward { 1 } else { count - 1 };
            merge.current = (merge.current + step) % count;
            self.show_conflict(window, cx);
        }
    }

    /// Bring the current conflict into view in all the panes.
    fn show_conflict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, merge)) = self.active_merge() else {
            return;
        };
        let Some(conflict) = merge.conflicts.get(merge.current).cloned() else {
            return;
        };
        let text = merge.result.read(cx).text().to_string();
        let sides = [
            (merge.ours.clone(), taken(&text, &conflict, Take::Ours)),
            (merge.theirs.clone(), taken(&text, &conflict, Take::Theirs)),
        ];
        let result = merge.result.clone();
        for (editor, part) in sides {
            let at = editor.read(cx).text().to_string().find(&part);
            if let Some(at) = at.filter(|_| !part.is_empty()) {
                let line = editor.read(cx).text().offset_to_point(at).row;
                editing::center(&editor, line, cx);
                editor.update(cx, |editor, cx| editor.set_selected_range(at..at, cx));
            }
        }
        let line = conflict.lines.start;
        result.update(cx, |editor, cx| {
            let start = editor.text().line_start_offset(line);
            editor.set_selected_range(start..start, cx);
            editor.focus(window, cx);
        });
        editing::center(&result, line, cx);
        cx.notify();
    }

    pub(super) fn take_side(&mut self, take: Take, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, merge)) = self.active_merge() else {
            return;
        };
        let Some(conflict) = merge.conflicts.get(merge.current).cloned() else {
            return;
        };
        let result = merge.result.clone();
        let text = result.read(cx).text().to_string();
        let new = taken(&text, &conflict, take);
        result.update(cx, |editor, cx| {
            let start = editor.text().line_start_offset(conflict.lines.start);
            let end = if conflict.lines.end < editor.text().lines_len() {
                editor.text().line_start_offset(conflict.lines.end)
            } else {
                editor.text().len()
            };
            editor.set_selected_range(start..end, cx);
            editor.replace(new, window, cx);
        });
        // The editor tells of its change only later, and what follows must not
        // look for conflicts in lines that are gone.
        self.merge_changed(&result, cx);
        if super::config::settings(cx).next_conflict {
            self.show_conflict(window, cx);
        }
    }

    pub(super) fn save_merge(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(Content::Merge(merge)) = self.tab(id).map(|tab| &tab.content) else {
            return false;
        };
        let path = merge.path();
        if Stamp::of(&path).is_some_and(|now| Some(now) != merge.stamp) {
            let name = crate::files::name_of(&path);
            let question = Question {
                title: "Write over the file".into(),
                text: format!(
                    "Another program changed {name} since it was opened here. The result takes the place of what it wrote."
                ),
                items: Vec::new(),
                accept: "Write over it",
                typed: None,
                danger: true,
                tick: None,
                other: None,
                then: Act::SaveMergeOver(id),
            };
            self.show_dialog(Dialog::Ask(Box::new(question)), cx);
            return false;
        }
        let text = merge.result.read(cx).text().to_string();
        let saved = disk::save(&path, &text, merge.format);
        match saved {
            Ok(stamp) => {
                if let Some(Content::Merge(merge)) = self.tab_mut(id).map(|tab| &mut tab.content) {
                    merge.dirty = false;
                    merge.stamp = Some(stamp);
                }
                self.reread_files(cx);
                cx.notify();
                true
            }
            Err(e) => {
                log::warn!("cannot write {}: {e:?}", crate::files::logged(&path));
                self.notify("Couldn't save the result", None, cx);
                false
            }
        }
    }

    /// The user has seen that the file is another one and wants the result.
    pub(super) fn save_merge_over(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(Content::Merge(merge)) = self.tab_mut(id).map(|tab| &mut tab.content) {
            merge.stamp = Stamp::of(&merge.path());
        }
        self.save_merge(id, cx);
    }

    /// Save the result, tell git that the file is done and close the tab.
    fn finish_merge(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Content::Merge(merge)) = self.tab(id).map(|tab| &tab.content) else {
            return;
        };
        let (root, name) = (merge.root.clone(), merge.name.clone());
        if !merge.conflicts.is_empty() {
            self.notify("Some conflicts are left in the result", None, cx);
            return;
        }
        // Outside git there is nothing to tell: the file is saved.
        if merge.target.is_some() {
            if self.save_merge(id, cx) {
                self.close_now(&[id], window, cx);
            }
            return;
        }
        if self.save_merge(id, cx) {
            self.close_now(&[id], window, cx);
            // Closing turned the window to the repository of the next tab.
            self.aim_at(&root, cx);
            self.show_changes(cx);
            self.stage_files(vec![name], true, cx);
        }
    }

    /// A file that is in conflict no more needs no merge editor.
    pub(super) fn refresh_merges(&mut self, root: &Path, cx: &mut Context<Self>) {
        let status = self
            .repository_at(root)
            .and_then(|repository| repository.status.as_ref());
        let Some(status) = status else {
            return;
        };
        let left: Vec<String> = status.conflicts.iter().map(|e| e.name.clone()).collect();
        let over: Vec<u64> = self
            .tabs()
            .filter_map(|tab| match &tab.content {
                Content::Merge(merge)
                    if merge.target.is_none()
                        && merge.root == root
                        && !merge.dirty
                        && !left.contains(&merge.name) =>
                {
                    Some(tab.id)
                }
                _ => None,
            })
            .collect();
        if over.is_empty() {
            return;
        }
        self.in_window(cx, move |this, window, cx| {
            this.close_now(&over, window, cx)
        });
    }

    // Drawing

    pub(super) fn merge_view(&mut self, id: u64, _: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(Content::Merge(merge)) = self.tab(id).map(|tab| &tab.content) else {
            return div();
        };
        let p = palette(cx);
        let branch = self
            .status()
            .map(|status| status.head())
            .unwrap_or_default();
        let left = merge.conflicts.len();
        let count = if left == 0 {
            "Every conflict is resolved".to_string()
        } else {
            format!("Conflict {} of {left}", merge.current + 1)
        };
        let act = |take: Take| {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx| {
                    this.take_side(take, window, cx);
                },
            )
        };
        let bar = div()
            .h(u(38.))
            .px(u(12.))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .border_b_1()
            .border_color(hsla(p.line))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(merge.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .debug_selector(|| "merge.count".into())
                    .font_features(tabular_numbers())
                    .text_color(hsla(p.muted))
                    .child(count),
            )
            .child(
                chip(
                    "merge.base",
                    "before",
                    "Show the text both sides began with",
                    merge.show_base,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Content::Merge(merge)) =
                        this.tab_mut(id).map(|tab| &mut tab.content)
                    {
                        merge.show_base = !merge.show_base;
                        cx.notify();
                    }
                })),
            )
            .when(left > 0, |bar| {
                bar.child(
                    icon_button("merge.previous", "up", "Previous conflict", cx).on_click(
                        cx.listener(|this, _, window, cx| this.turn_conflict(false, window, cx)),
                    ),
                )
                .child(
                    icon_button("merge.next", "down", "Next conflict", cx).on_click(
                        cx.listener(|this, _, window, cx| this.turn_conflict(true, window, cx)),
                    ),
                )
                .child(button("Take ours", cx).on_click(act(Take::Ours)))
                .child(button("Take theirs", cx).on_click(act(Take::Theirs)))
                .child(button("Take both", cx).on_click(act(Take::Both)))
            })
            .child(
                main_button(
                    if merge.target.is_some() {
                        "Save and close"
                    } else {
                        "Mark as resolved"
                    },
                    false,
                    cx,
                )
                .when(left > 0, |button| inactive(button, cx))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.finish_merge(id, window, cx)),
                ),
            );
        let pane = |title: String, editor: &Entity<EditorState>, readonly: bool| {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(pane_head(title, cx))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .when(!readonly, |view| {
                            view.key_context("Code")
                                .debug_selector(|| "merge.result".into())
                        })
                        .child(code(editor, readonly, cx)),
                )
        };
        let line = || div().w(px(1.)).h_full().flex_none().bg(hsla(p.line));
        let [ours, base, theirs] = match &merge.target {
            Some((_, [left, right, base])) => [
                format!("Left: {left}"),
                format!("Base: {base}"),
                format!("Right: {right}"),
            ],
            None => [
                format!("Ours: {branch}"),
                "Before both".into(),
                format!("Theirs: {}", merge.incoming),
            ],
        };
        let sides = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(pane(ours, &merge.ours, true))
            .when(merge.show_base, |row| {
                row.child(line()).child(pane(base, &merge.base, true))
            })
            .child(line())
            .child(pane(theirs, &merge.theirs, true));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar)
            .child(sides)
            .child(div().h(px(1.)).w_full().flex_none().bg(hsla(p.line)))
            .child(pane("Result".into(), &merge.result, false))
    }
}

impl MergeTab {
    /// Find the conflicts again and colour them.
    fn count(&mut self, text: &str) {
        self.conflicts = conflicts(text);
        self.current = self.current.min(self.conflicts.len().saturating_sub(1));
        let marks = self
            .conflicts
            .iter()
            .flat_map(|conflict| {
                [
                    (conflict.ours.clone(), Mark::Added),
                    (conflict.theirs.clone(), Mark::Deleted),
                ]
            })
            .collect();
        self.result_tints.set(marks);
    }
}

/// The lines a side changed against the ancestor.
fn added_marks(base: &str, side: &str) -> Vec<(Range<usize>, Mark)> {
    diff::marks(base, side)
        .into_iter()
        .filter(|(lines, _)| !lines.is_empty())
        .collect()
}

fn pane_head(title: String, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .h(u(26.))
        .px(u(12.))
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .bg(hsla(p.panel))
        .border_b_1()
        .border_color(hsla(p.line))
        .text_size(u(11.))
        .text_color(hsla(p.muted))
        .child(drawing("file", 12., hsla(p.muted)))
        .child(title)
}

fn code(editor: &Entity<EditorState>, readonly: bool, cx: &App) -> Editor {
    let p = palette(cx);
    let size = config::settings(cx).font_size as f32;
    Editor::new(editor)
        .appearance(false)
        .bordered(false)
        .readonly(readonly)
        .size_full()
        .font_family(mono(cx))
        .text_size(px(size))
        .line_height(px(config::settings(cx).line_height as f32))
        .gutter_style(
            GutterStyle::default()
                .with_line_number_color(hsla(p.gutter))
                .with_line_number_font_size(px((size - 2.).max(8.))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    const TEXT: &str = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> side\nb\n";

    #[test]
    fn conflicts_are_found_by_their_markers() {
        let found = conflicts(TEXT);
        assert_eq!(
            found,
            [Conflict {
                lines: 1..6,
                ours: 2..3,
                theirs: 4..5,
            }]
        );
        assert_eq!(taken(TEXT, &found[0], Take::Ours), "ours\n");
        assert_eq!(taken(TEXT, &found[0], Take::Theirs), "theirs\n");
        assert_eq!(taken(TEXT, &found[0], Take::Both), "ours\ntheirs\n");
    }

    #[test]
    fn the_part_of_the_ancestor_belongs_to_neither_side() {
        let text = "<<<<<<< a\n1\n||||||| b\n0\n=======\n2\n>>>>>>> c";
        let found = conflicts(text);
        assert_eq!(
            (found[0].ours.clone(), found[0].theirs.clone()),
            (1..2, 5..6)
        );
        assert_eq!(taken(text, &found[0], Take::Ours), "1\n");
    }

    #[test]
    fn half_a_conflict_and_a_heading_are_none() {
        assert!(conflicts("<<<<<<< a\n1\n").is_empty());
        assert!(conflicts("Title\n=======\ntext\n").is_empty());
        assert!(conflicts("<<<<<<<<< a\n=======\n>>>>>>> b\n").is_empty());
    }
}
