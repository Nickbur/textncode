//! A file in an editor (spec 3): its text, how it is saved, what differs from
//! the last commit, and what is wrong with it.

use super::tabs::Content;
use super::theme::{hsla, palette};
use super::{Workbench, config};
use crate::files::disk::{self, LONG_LINE, Loaded, SaveError, Stamp, Tier};
use crate::git::blame::Source;
use crate::git::diff::Mark;
use crate::settings::Settings;
use crate::text::editorconfig::Rules;
use crate::text::encoding::Format;
use crate::text::language::{self, Language};
use crate::text::outline::Symbol;
use crate::text::syntax::Role;
use crate::text::words::Words;
use crate::text::{lines, tags};
use gpui_kit::component::input::{
    EditorState, InputEvent, LineDecoration, LineDecorationProvider, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Rope, TabSize,
};
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Texts longer than this are shown first and wrapped then.
const WRAPS_LATE: usize = 512 * 1024;

/// What stands between the user and the file; shown above the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    ChangedOnDisk,
    Deleted,
    /// Some bytes mean nothing in the encoding.
    Lossy,
    ReadOnly,
    /// The encoding has no bytes for this character.
    Unencodable(char),
    SaveFailed(String),
    /// A part of the file can't be read.
    ReadFailed(String),
    /// Another program wrote over a file that is read in parts: what nobody
    /// touched here is gone.
    Overwritten,
    /// A side of a comparison has grown into a file that is read in parts.
    TooLarge,
}

impl Trouble {
    pub fn of(error: SaveError) -> Trouble {
        match error {
            SaveError::ReadOnly => Trouble::ReadOnly,
            SaveError::Unencodable(c) => Trouble::Unencodable(c),
            SaveError::Failed(why) => Trouble::SaveFailed(why),
        }
    }
}

/// What stands on the disk under the name of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnDisk {
    /// What was read from there or written to it last.
    Same,
    /// Another program wrote something else.
    Another(Stamp),
    Gone,
}

/// Whether a file is indented with spaces, and how wide: what the project asks
/// for, what the text has already, or what the settings say.
pub(super) fn indentation(text: &str, rules: &Rules, settings: &Settings) -> (bool, usize) {
    let usual = (settings.spaces, settings.tab_width);
    match rules.spaces.filter(|_| settings.editorconfig) {
        Some(spaces) => (spaces, rules.width.unwrap_or(usual.1)),
        None => lines::detect_indent(text).unwrap_or(usual),
    }
}

/// The symbols of a file, each with its indent.
pub(crate) type Symbols = Rc<Vec<(Symbol, usize)>>;

/// Lines from 0 with what happened to them.
pub(crate) type Marks = Vec<(Range<usize>, Mark)>;

/// Lines in the colours of the diff.
#[derive(Clone, Default)]
pub(crate) struct Tints(Rc<RefCell<Marks>>);

impl Tints {
    pub fn set(&self, marks: Marks) {
        self.0.replace(marks);
    }

    pub fn get(&self) -> Marks {
        self.0.borrow().clone()
    }
}

/// The colour of a mark beside a line: what was removed, what was added or
/// changed, and in a comparison what only moved.
pub(crate) fn mark_colour(mark: Mark, p: super::theme::Palette) -> u32 {
    match mark {
        Mark::Deleted => p.remove,
        Mark::Moved => p.accent,
        Mark::Added | Mark::Modified => p.add,
    }
}

impl LineDecorationProvider for Tints {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let p = palette(cx);
        self.0
            .borrow()
            .iter()
            .filter(|(lines, _)| lines.start < rows.end && lines.end > rows.start)
            .flat_map(|(lines, mark)| {
                let colour = hsla(mark_colour(*mark, p)).opacity(0.1);
                (lines.start.max(rows.start)..lines.end.min(rows.end))
                    .map(move |row| LineDecoration::new(row).with_background(colour))
            })
            .collect()
    }
}

pub(crate) struct TextTab {
    pub path: Option<PathBuf>,
    pub name: String,
    /// What a tab without a file is called by: its first line.
    pub first_line: String,
    /// The file in the repository whose old version this is.
    pub version_of: Option<PathBuf>,
    /// A side of a comparison that has no file.
    pub is_copy: bool,
    /// Where the file lies, when a link led to it.
    pub link: Option<PathBuf>,
    /// Where a long text goes once its lines are wrapped.
    pub scroll_after: Rc<Cell<f64>>,
    /// The setting for wrapping as the editor has it.
    wraps: Cell<bool>,
    pub editor: Entity<EditorState>,
    pub format: Format,
    pub language: &'static Language,
    pub tier: Tier,
    pub size: u64,
    pub spaces: bool,
    pub width: usize,
    /// The project asks for this way of indenting.
    pub indent_asked: bool,
    /// What `.editorconfig` asks for on saving.
    pub trim: Option<bool>,
    pub final_newline: Option<bool>,
    /// The text as it is on the disk.
    pub saved: Rope,
    pub saved_format: Format,
    pub dirty: bool,
    pub stamp: Option<Stamp>,
    pub read_only: bool,
    pub trouble: Option<Trouble>,
    /// git waits until the file is saved or the tab is closed.
    pub waiting: Option<super::rebase::Waiting>,
    /// The text in the index, which the marks are counted against.
    pub base: Option<Arc<String>>,
    pub tints: Tints,
    pub notes: super::note_marks::Watched,
    pub sheet: super::paint::Sheet,
    pub layer: super::overlay::Layer,
    /// Set by an edit: the marks are out of date.
    pub stale: bool,
    pub hits: RangeDecorationCollection,
    /// The words that differ, in a comparison of files.
    pub words: RangeDecorationCollection,
    /// The symbols with the version of the text they were read from.
    pub outline: RefCell<(u64, Symbols)>,
    /// The same for its words, which are offered while others are typed.
    pub vocabulary: RefCell<(Option<u64>, Rc<Words>)>,
    /// The tag at the caret and its partner, when they have one name.
    pub linked: Option<Linked>,
    pair: RangeDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    pub blame: Option<Vec<Arc<Source>>>,
    pub show_blame: bool,
    _subscriptions: Vec<Subscription>,
}

/// Two tags that are edited together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Linked {
    own: Range<usize>,
    other: Range<usize>,
    /// The length of the text they were found in.
    length: usize,
}

impl Linked {
    /// After a change of the text: what the other tag is called now, and where
    /// it stands. `None` when something else was changed.
    fn follow(&self, text: &str) -> Option<(Range<usize>, String)> {
        let rest = text.get(self.own.start..)?;
        let part = |c: char| c.is_alphanumeric() || "-_.:".contains(c);
        let name: String = rest.chars().take_while(|c| part(*c)).collect();
        let grown = text.len() as isize - self.length as isize;
        if name.len() as isize - self.own.len() as isize != grown {
            return None;
        }
        let shift = if self.other.start > self.own.start {
            grown
        } else {
            0
        };
        let start = self.other.start.checked_add_signed(shift)?;
        let other = start..start + self.other.len();
        (text.get(other.clone())? != name).then_some((other, name))
    }
}

/// What a new tab is made of.
pub(crate) struct Contents {
    pub path: Option<PathBuf>,
    pub name: String,
    pub text: String,
    pub format: Format,
    pub rules: Rules,
    pub tier: Tier,
    pub size: u64,
    pub stamp: Option<Stamp>,
    pub read_only: bool,
    pub lossy: bool,
    /// The name that tells the language of a text without a file.
    pub named_like: Option<PathBuf>,
}

impl TextTab {
    /// A copy of a text without a file, as a side of a comparison. It counts
    /// as saved until somebody types into it.
    pub fn copied(
        name: String,
        text: String,
        like: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> TextTab {
        let contents = Contents {
            text,
            named_like: like,
            ..Contents::untitled(name, Format::default())
        };
        let mut tab = TextTab::new(contents, window, cx);
        tab.version_of = None;
        tab.is_copy = true;
        tab
    }
}

impl Contents {
    pub fn untitled(name: String, format: Format) -> Contents {
        Contents {
            path: None,
            name,
            text: String::new(),
            format,
            rules: Rules::default(),
            tier: Tier::Full,
            size: 0,
            stamp: None,
            read_only: false,
            lossy: false,
            named_like: None,
        }
    }

    pub fn of_file(path: PathBuf, loaded: Loaded, rules: Rules) -> Contents {
        Contents {
            name: crate::files::name_of(&path),
            path: Some(path),
            text: loaded.decoded.text,
            format: loaded.decoded.format,
            rules,
            tier: loaded.tier,
            size: loaded.stamp.size,
            stamp: Some(loaded.stamp),
            read_only: loaded.read_only,
            lossy: loaded.decoded.lossy,
            named_like: None,
        }
    }
}

impl TextTab {
    pub fn new(contents: Contents, window: &mut Window, cx: &mut Context<Workbench>) -> TextTab {
        let settings = config::settings(cx).clone();
        let language = language::of(
            contents.path.as_deref().or(contents.named_like.as_deref()),
            &contents.text,
            &settings.file_types,
        );
        let (spaces, width) = indentation(&contents.text, &contents.rules, &settings);
        let saved = Rope::from(contents.text.as_str());
        let tier = if settings.simplify_large {
            contents.tier
        } else {
            Tier::Full
        };
        let grammar = if tier == Tier::Full {
            language.id
        } else {
            "text"
        };
        let late = settings.word_wrap && wraps_late(&contents.text);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(grammar)
                .tab_size(TabSize {
                    tab_size: width,
                    hard_tabs: !spaces,
                })
                .indent_guides(settings.indent_guides)
                .folding(true)
                .auto_close(settings.auto_close)
                .soft_wrap(settings.word_wrap && !late)
                .show_whitespaces(settings.show_whitespace)
                // The find bar is the app's own: it knows words and regular
                // expressions (spec 6.1).
                .searchable(false)
                .default_value(contents.text)
        });
        let scroll_after: Rc<Cell<f64>> = Rc::default();
        if late {
            wrap_after_a_frame(editor.downgrade(), scroll_after.clone(), window, cx);
        }
        let events = cx.subscribe_in(&editor, window, Workbench::editor_event);
        let moves = cx.observe(&editor, |this, editor, cx| {
            this.caret_moved(&editor, cx);
            this.leave_words(&editor, cx);
            if this.text().is_some_and(|text| text.editor == editor) {
                this.note_spot(cx);
            }
            cx.notify();
        });
        Workbench::lead_names(&editor, cx);
        let tints = Tints::default();
        let sheet = super::paint::sheet();
        let (hits, words, pair, ruler, notes) = editor.update(cx, |editor, cx| {
            let shown = if tier == Tier::Full {
                language
            } else {
                language::plain()
            };
            editor.set_highlighter_factory(super::paint::factory(shown, sheet.clone()), cx);
            editor.create_line_decorations_collection(Rc::new(tints.clone()), cx);
            (
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_overview_ruler_decorations_collection(Vec::new(), cx),
                editor.create_overview_ruler_decorations_collection(Vec::new(), cx),
            )
        });
        TextTab {
            link: contents.path.as_deref().and_then(disk::leads_to),
            path: contents.path,
            name: contents.name,
            first_line: if contents.named_like.is_some() {
                String::new()
            } else {
                first_line(&saved)
            },
            version_of: contents.named_like,
            is_copy: false,
            scroll_after,
            wraps: Cell::new(settings.word_wrap),
            editor,
            format: contents.format,
            saved_format: contents.format,
            language,
            tier,
            size: contents.size,
            spaces,
            width,
            indent_asked: contents.rules.spaces.is_some() && settings.editorconfig,
            trim: contents.rules.trim.filter(|_| settings.editorconfig),
            final_newline: contents
                .rules
                .final_newline
                .filter(|_| settings.editorconfig),
            saved,
            dirty: false,
            stamp: contents.stamp,
            read_only: contents.read_only,
            trouble: contents.lossy.then_some(Trouble::Lossy),
            waiting: None,
            base: None,
            tints,
            notes: super::note_marks::Watched::new(notes),
            sheet,
            layer: super::overlay::Layer::default(),
            stale: false,
            hits,
            words,
            outline: RefCell::new((u64::MAX, Rc::default())),
            vocabulary: RefCell::default(),
            linked: None,
            pair,
            ruler,
            blame: None,
            show_blame: false,
            _subscriptions: vec![events, moves],
        }
    }

    /// Where the file lies, also when a link led to it.
    pub fn real_path(&self) -> Option<PathBuf> {
        self.link.clone().or_else(|| self.path.clone())
    }

    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }

    /// What the part of a line at these bytes is, as far as it is colored.
    pub fn role_at(&self, row: usize, column: usize) -> Option<Role> {
        let sheet = self.sheet.borrow();
        let spans = sheet.spans(row).iter();
        spans
            .skip_while(|span| span.to <= column)
            .map(|span| span.role)
            .next()
    }

    /// Compare with the disk; whether the answer is another one than before.
    pub fn look_dirty(&mut self, cx: &App) -> bool {
        let dirty = self.format != self.saved_format || *self.editor.read(cx).text() != self.saved;
        std::mem::replace(&mut self.dirty, dirty) != dirty
    }

    /// Look whether another program wrote into the file; `None` for a text
    /// that never was in one. A file that only got another date, as after a
    /// branch was switched forth and back, is the same.
    pub fn look_at_disk(&mut self) -> Option<OnDisk> {
        let (path, stamp) = (self.path.as_deref()?, self.stamp?);
        let Some(now) = Stamp::of(path) else {
            return Some(OnDisk::Gone);
        };
        if now == stamp {
            return Some(OnDisk::Same);
        }
        let charset = self.saved_format.charset;
        let is_same = now.size == stamp.size
            && disk::read(path, Some(charset), charset, true).is_ok_and(|loaded| {
                loaded.decoded.format.ending == self.saved_format.ending
                    && self.saved == loaded.decoded.text.as_str()
            });
        if is_same {
            self.stamp = Some(now);
            return Some(OnDisk::Same);
        }
        Some(OnDisk::Another(now))
    }

    /// The file is another one and the text has unsaved changes: both stay
    /// until the user has chosen.
    pub fn is_overtaken(&mut self, now: Stamp) {
        self.stamp = Some(now);
        self.trouble = Some(Trouble::ChangedOnDisk);
    }

    /// Show the marks in the text and beside the scrollbar.
    pub fn show_marks(&self, marks: Marks, cx: &mut App) {
        self.tints.set(marks);
        self.draw_ruler(&[], cx);
        self.editor.update(cx, |_, cx| cx.notify());
    }

    /// The scrollbar shows the changes on its left and the matches of the
    /// search on its right.
    pub fn draw_ruler(&self, matches: &[Range<usize>], cx: &mut App) {
        let p = palette(cx);
        let rope = self.editor.read(cx).text().clone();
        let mut marks: Vec<OverviewRulerDecoration> = self
            .tints
            .get()
            .into_iter()
            .map(|(lines, mark)| {
                let start = start_of(&rope, lines.start);
                let end = start_of(&rope, lines.end.max(lines.start + 1));
                OverviewRulerDecoration::new(start..end.max(start))
                    .with_lane(OverviewRulerLane::Left)
                    .with_color(hsla(mark_colour(mark, p)))
            })
            .collect();
        // More marks than the scrollbar has pixels only cost time.
        marks.extend(matches.iter().take(2000).map(|hit| {
            OverviewRulerDecoration::new(hit.clone())
                .with_lane(OverviewRulerLane::Right)
                .with_color(hsla(p.muted))
        }));
        self.ruler.set(marks, cx);
    }

    /// Light up the matches of the search, the current one in a frame.
    pub fn show_matches(&self, matches: &[Range<usize>], current: Option<usize>, cx: &mut App) {
        let p = palette(cx);
        // Only the matches near the current one are drawn when there are very
        // many; the rest is off the screen anyway.
        let around = current.unwrap_or(0);
        let from = around.saturating_sub(2000);
        let shown = matches.iter().enumerate().skip(from).take(4000);
        let mut decorations: Vec<RangeDecoration> = shown
            .map(|(_, hit)| {
                RangeDecoration::new(hit.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(hsla(p.select))
            })
            .collect();
        if let Some(hit) = current.and_then(|index| matches.get(index)) {
            decorations.push(RangeDecoration::new(hit.clone()).with_color(hsla(p.accent)));
        }
        self.hits.set(decorations, cx);
        self.draw_ruler(matches, cx);
    }
}

/// Whether the lines are wrapped only after the text is on the screen. Before
/// its first frame an editor learns its font, its size and its width one after
/// the other, and wraps everything again each time. A very long line has to be
/// wrapped at once: drawing it whole takes longer still.
fn wraps_late(text: &str) -> bool {
    text.len() > WRAPS_LATE && text.split('\n').all(|line| line.len() <= LONG_LINE)
}

fn wrap_after_a_frame(
    editor: WeakEntity<EditorState>,
    scroll: Rc<Cell<f64>>,
    window: &mut Window,
    cx: &mut App,
) {
    const FRAME: Duration = Duration::from_millis(16);
    window
        .spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let drawn = editor.read_with(cx, |editor, _| editor.line_height().is_some());
                match drawn {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
            let _ = cx.update(|window, cx| {
                if let Some(editor) = editor.upgrade()
                    && config::settings(cx).word_wrap
                {
                    wrap_in_place(&editor, scroll.get(), window, cx);
                }
            });
        })
        .detach();
}

/// Wrap the lines and keep what is on the screen, or go where `scroll` says.
fn wrap_in_place(editor: &Entity<EditorState>, scroll: f64, window: &mut Window, cx: &mut App) {
    let row = super::preview::first_row(editor.read(cx)).unwrap_or(0);
    editor.update(cx, |editor, cx| editor.set_soft_wrap(true, window, cx));
    if scroll != 0. {
        editor.update(cx, |editor, cx| editor.set_scroll_y_f64(scroll, cx));
    } else if row > 0 {
        super::preview::scroll_to_row(editor, row, cx);
    }
}

/// The first words of a text, short enough for a tab.
fn first_line(text: &Rope) -> String {
    use gpui_kit::component::input::RopeExt as _;
    text.iter_lines()
        .take(50)
        .map(|line| line.chars().take(60).collect::<String>())
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
        .unwrap_or_default()
}

/// The byte a line starts at; the end of the text past the last one.
fn start_of(rope: &Rope, line: usize) -> usize {
    use gpui_kit::component::input::RopeExt as _;
    if line < rope.lines_len() {
        rope.line_start_offset(line)
    } else {
        rope.len()
    }
}

/// Write the new name into the other tag, with the caret where it is.
fn rename_tag(
    editor: &Entity<EditorState>,
    other: Range<usize>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |editor, cx| {
        let grown = name.len() as isize - other.len() as isize;
        let caret = editor.cursor();
        let caret = if other.start < caret {
            caret.saturating_add_signed(grown)
        } else {
            caret
        };
        editor.set_selected_range(other, cx);
        editor.replace(name.to_string(), window, cx);
        editor.set_selected_range(caret..caret, cx);
    });
}

impl Workbench {
    /// Find the tag that belongs to the one at the caret.
    fn caret_moved(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let links = config::settings(cx).linked_tags;
        let Some(text) = self
            .tab_of_editor(editor)
            .and_then(|tab| tab.text_tab_mut())
            .filter(|text| tags::has_tags(text.language.name))
        else {
            return;
        };
        let state = editor.read(cx);
        let now = state.text().to_string();
        let found = tags::pair(&now, state.cursor()).map(|(own, other)| Linked {
            own,
            other,
            length: now.len(),
        });
        // The caret stands behind the last letter while a name is typed; a
        // change is followed before this is worked out again.
        if found == text.linked {
            return;
        }
        let colour = hsla(palette(cx).select).opacity(0.8);
        let marks = found.iter().flat_map(|linked| {
            [linked.own.clone(), linked.other.clone()].map(|range| {
                RangeDecoration::new(range)
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(colour)
            })
        });
        let marks = marks.collect();
        let pair = text.pair.clone();
        text.linked = found.filter(|_| links);
        pair.set(marks, cx);
    }

    fn editor_event(
        &mut self,
        editor: &Entity<EditorState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change if let Some((id, side)) = self.pair_of_editor(editor) => {
                self.pair_changed(id, side, window, cx);
            }
            InputEvent::Change => {
                let Some(tab) = self.tab_of_editor(editor) else {
                    return;
                };
                if let Some(text) = tab.text_tab_mut() {
                    text.look_dirty(cx);
                    text.stale = true;
                    if text.path.is_none() {
                        text.first_line = first_line(text.editor.read(cx).text());
                    }
                }
                let linked = tab.text_tab_mut().and_then(|text| {
                    let linked = text.linked.take()?;
                    linked.follow(&text.text(cx))
                });
                if let Some((other, name)) = linked {
                    let editor = editor.clone();
                    window.defer(cx, move |window, cx| {
                        rename_tag(&editor, other, &name, window, cx)
                    });
                }
                // Editing turns a preview into a tab that stays (spec 2.1).
                tab.preview &= !tab.is_dirty();
                self.matches_changed(cx);
                self.refresh_previews(cx);
                self.words_typed(editor, cx);
                self.settle(window, cx);
                cx.notify();
            }
            InputEvent::Focus => {
                self.pair_focused(editor);
                self.focused_editor(editor, cx);
            }
            InputEvent::Blur => self.word_menu = None,
            _ => {}
        }
    }

    /// The settings were changed in some window.
    pub(super) fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = config::settings(cx).clone();
        for tab in self.tabs() {
            // Two compared files stay line beside line, so they never wrap.
            let is_beside = matches!(tab.content, Content::Pair(_));
            for text in tab.texts() {
                // Everything is wrapped again by this, and a file that is
                // opened changes the settings, too.
                let wraps =
                    !is_beside && text.wraps.replace(settings.word_wrap) != settings.word_wrap;
                text.editor.update(cx, |editor, cx| {
                    if wraps {
                        editor.set_soft_wrap(settings.word_wrap, window, cx);
                    }
                    editor.set_show_whitespaces(settings.show_whitespace, window, cx);
                    editor.set_auto_close(settings.auto_close, window, cx);
                    editor.set_indent_guides(settings.indent_guides, window, cx);
                });
            }
        }
        for huge in self.tabs().filter_map(super::tabs::Tab::huge_tab) {
            huge.editor.update(cx, |_, cx| cx.notify());
        }
        self.tree_settings(cx);
        self.repaint_diffs(cx);
        self.review_order.take();
        let ids: Vec<u64> = self.tabs().map(|tab| tab.id).collect();
        for id in ids {
            self.order_between(id, cx);
        }
        if std::mem::replace(&mut self.overlook, settings.overlook) != settings.overlook {
            self.overlook_again(cx);
        }
        cx.notify();
    }

    /// A comparison keeps the colours it was painted with; with another theme
    /// it is painted again.
    pub(super) fn repaint_diffs(&mut self, cx: &mut Context<Self>) {
        let look = super::theme::look();
        if std::mem::replace(&mut self.look, look) == look {
            return;
        }
        for tab in self.tabs() {
            let state = match &tab.content {
                Content::Versions(versions) => &versions.state,
                _ => match tab.diff() {
                    Some(diff) => &diff.state,
                    None => continue,
                },
            };
            state.update(cx, |state, cx| {
                state.set_syntax_highlighter(super::paint::diff_painter(look), cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_other_tag_follows_the_name_that_is_typed() {
        let text = "<div>x</div>";
        let (own, other) = tags::pair(text, 2).unwrap();
        let linked = Linked {
            own,
            other,
            length: text.len(),
        };
        let (range, name) = linked.follow("<divs>x</div>").unwrap();
        assert_eq!((range, name.as_str()), (9..12, "divs"));
        assert_eq!(linked.follow("<di>x</div>").unwrap().0, 7..10);
        assert_eq!(linked.follow("<div>xy</div>"), None);
        assert_eq!(linked.follow(text), None);
        assert_eq!(linked.follow("<"), None);
        let (own, other) = tags::pair(text, 10).unwrap();
        let back = Linked {
            own,
            other,
            length: text.len(),
        };
        assert_eq!(back.follow("<div>x</p>").unwrap(), (1..4, "p".into()));
    }

    #[test]
    fn a_text_is_called_by_its_first_words() {
        assert_eq!(
            first_line(&Rope::from("\n  \n  hello there \nmore")),
            "hello there"
        );
        assert_eq!(first_line(&Rope::from("")), "");
        assert_eq!(first_line(&Rope::from("x".repeat(90).as_str())).len(), 60);
    }
}
