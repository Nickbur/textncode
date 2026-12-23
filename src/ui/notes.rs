//! Notes on lines (spec 8.11): the field they are written in, how one looks
//! with its answers, and what the buttons do. A comparison shows them below
//! their lines, the editor in a card.

use super::controls::{drawing, inactive, link, main_button, text_button};
use super::note_places::{Compared, Spots};
use super::notices::Offered;
use super::tabs::Content;
use super::theme::{CONTROL, hsla, mono, palette, u};
use super::{Workbench, config};
use crate::git::log::age;
use crate::notes::place::{Anchor, Place};
use crate::notes::{Note, State, Subject, is_related, now};
use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide, DiffState,
};
use gpui_kit::component::input::{InputEvent, RopeExt as _, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The field below a line, among the notes of a comparison.
const FIELD: &str = "note.field";
const NOTE: &str = "note";
/// So many lines of what stood there are shown.
const QUOTED: usize = 6;

/// What the field is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Purpose {
    /// A note on lines of a file, counted from 0. Those of an older version are
    /// other lines.
    New {
        file: PathBuf,
        lines: Range<usize>,
        removed: bool,
    },
    Answer(u64),
    Reword(u64),
}

/// The note or the answer that is being written. A window has one field for
/// all of them.
pub(crate) struct Writing {
    pub tab: u64,
    pub purpose: Purpose,
    /// What a new note is about, and the line of a comparison it stands below.
    subject: Option<Subject>,
    below: Option<(DiffSide, usize)>,
    pub input: Entity<TextareaState>,
    _typed: Subscription,
}

/// The card with notes over an editor, below a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub tab: u64,
    /// Which text of the tab it is about.
    pub side: usize,
    /// The line of a note that is written, from 0. The other ones know their
    /// place.
    pub row: usize,
    pub ids: Vec<u64>,
}

#[derive(Default)]
pub(crate) struct NotesView {
    pub writing: Option<Writing>,
    /// What was typed into a field that was closed.
    unfinished: HashMap<Purpose, String>,
    /// The fixed notes that are shown whole.
    unfolded: HashSet<u64>,
    pub card: Option<Card>,
    /// The note whose card opens once its file is there.
    pub aim: Option<u64>,
    /// The list shows the closed ones.
    pub shows_closed: bool,
    /// What each notice of closing closed, for its `Undo`.
    closed: HashMap<u64, Vec<u64>>,
    closings: u64,
    /// An agent waits for the notes of this folder.
    pub agent_waits: bool,
    /// Where the notes of this window stand in the files on the disk.
    pub places: HashMap<u64, Place>,
    pub scroll: ScrollHandle,
}

impl Workbench {
    /// Hear of every change of the notes, whoever made it.
    pub(super) fn listen_to_notes(cx: &mut Context<Self>) {
        let book = config::notes(cx);
        let mut version = book.version();
        cx.spawn(async move |this, cx| {
            loop {
                version = book.changed(version).await;
                let told = this.update(cx, |this, cx| {
                    this.refresh_note_places(cx);
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The agents that wait hear when the last window with their folder goes.
    pub(super) fn tell_shown_folders(cx: &mut App) {
        let folders = super::workbenches(cx)
            .iter()
            .filter_map(|window| Some(window.read(cx).project.as_ref()?.folder.clone()))
            .collect();
        config::notes(cx).show(folders);
    }

    /// Whether the list of this window has a note.
    pub(super) fn is_note_here(&self, note: &Note) -> bool {
        match &self.project {
            Some(project) => {
                note.file.starts_with(&project.folder)
                    || self
                        .tabs()
                        .any(|tab| tab.path() == Some(note.file.as_path()))
            }
            None => true,
        }
    }

    /// Look where the notes stand in the files on the disk. An agent rewrites
    /// the lines more than once, so every step is followed.
    pub(super) fn refresh_note_places(&mut self, cx: &mut Context<Self>) {
        self.notes.agent_waits = self.waiting_agents(cx).is_some();
        let book = config::notes(cx);
        let notes = book.notes();
        let files: HashSet<PathBuf> = notes
            .iter()
            .filter(|note| note.is_open() && self.is_note_here(note))
            .map(|note| note.file.clone())
            .collect();
        if files.is_empty() {
            self.notes.places.clear();
            return;
        }
        let looking = cx.background_spawn(async move {
            let mut places = HashMap::new();
            for file in files {
                // A file that is too large keeps the places it had.
                if !file.is_file() {
                    for note in book.notes().iter().filter(|note| note.file == file) {
                        places.insert(note.id, Place::Gone(None));
                    }
                }
                let Some(text) = crate::notes::asks::text_of(&file) else {
                    continue;
                };
                let lines: Vec<&str> = text.lines().collect();
                book.follow(&file, &lines, &[]);
                for note in book.notes().iter().filter(|note| note.file == file) {
                    places.insert(note.id, note.place(&lines));
                }
            }
            places
        });
        cx.spawn(async move |this, cx| {
            let places = looking.await;
            let _ = this.update(cx, |this, cx| {
                if this.notes.places != places {
                    this.notes.places = places;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Writing

    /// Open the field. What was typed for the same purpose before is in it.
    fn begin_writing(
        &mut self,
        tab: u64,
        purpose: Purpose,
        subject: Option<Subject>,
        below: Option<(DiffSide, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_writing(cx);
        let text = self.notes.unfinished.remove(&purpose);
        let text = text.unwrap_or_else(|| match purpose {
            Purpose::Reword(id) => {
                let notes = config::notes(cx).notes();
                let note = notes.iter().find(|note| note.id == id);
                note.map(|note| note.text.clone()).unwrap_or_default()
            }
            _ => String::new(),
        });
        let hint = match purpose {
            Purpose::Answer(_) => "Answer",
            _ => "What should change here",
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(hint)
                .auto_grow(2, 10)
                .default_value(text)
        });
        let typed = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: true, ..
            } => this.keep_writing(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.notes.writing = Some(Writing {
            tab,
            purpose,
            subject,
            below,
            input,
            _typed: typed,
        });
        cx.notify();
    }

    /// Close the field and remember what is in it.
    fn leave_writing(&mut self, cx: &App) {
        let Some(writing) = self.notes.writing.take() else {
            return;
        };
        let text = writing.input.read(cx).value().to_string();
        if !text.trim().is_empty() {
            self.notes.unfinished.insert(writing.purpose, text);
        }
    }

    /// Close what is open of the notes: first the field, then the card. Says
    /// whether there was something.
    pub(super) fn close_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let card = self.notes.card.as_ref();
        let is_empty_card = card.is_some_and(|card| card.ids.is_empty());
        if self.notes.writing.is_some() {
            self.leave_writing(cx);
            if is_empty_card {
                self.notes.card = None;
            }
        } else if self.notes.card.take().is_none() {
            return false;
        }
        self.focus_active(window, cx);
        cx.notify();
        true
    }

    /// Ctrl+Enter, or the button of the field.
    fn keep_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_empty = |writing: &Writing| writing.input.read(cx).value().trim().is_empty();
        if self.notes.writing.as_ref().is_none_or(is_empty) {
            return;
        }
        if let Some(why) = self.put_down_writing(cx) {
            self.notify(why, None, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Make a note or an answer of what is in the field, and close it. A window
    /// that goes does the same: half a note is better than none. Says why it
    /// couldn't be.
    pub(super) fn put_down_writing(&mut self, cx: &App) -> Option<String> {
        let writing = self.notes.writing.take()?;
        let text = writing.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return None;
        }
        let book = config::notes(cx);
        let kept = match (&writing.purpose, writing.subject) {
            (Purpose::New { .. }, Some(subject)) => {
                let id = book.write(subject, &text, None, now());
                if let Some(card) = &mut self.notes.card {
                    card.ids.push(id);
                }
                Ok(())
            }
            (Purpose::New { .. }, None) => Ok(()),
            (Purpose::Answer(id), _) => book.answer(*id, None, &text, now()),
            (Purpose::Reword(id), _) => book.reword(*id, &text),
        };
        let why = kept.err()?;
        // Somebody took or closed it while this was written.
        self.notes.unfinished.insert(writing.purpose, text);
        Some(why)
    }

    /// The command: a note on the line of the caret or the selected lines, in
    /// the editor or in a comparison.
    pub(super) fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let (id, side) = (tab.id, tab.side());
        if let Some(diff) = tab.diff() {
            let selected = diff.state.read(cx).selected_lines();
            if let Some(range) = selected.or_else(|| diff.current_lines()) {
                self.note_in_comparison(id, &range, window, cx);
            }
            return;
        }
        if let Some(Content::Versions(tab)) = self.tab(id).map(|tab| &tab.content) {
            match tab.state.read(cx).selected_lines() {
                Some(range) => self.note_in_comparison(id, &range, window, cx),
                None => self.notify("Choose the lines first", None, cx),
            }
            return;
        }
        let Some(text) = self.text_at(id, side) else {
            return;
        };
        let Some(file) = text.real_path() else {
            self.notify("Save the file first: a note belongs to a file", None, cx);
            return;
        };
        let editor = text.editor.read(cx);
        let rope = editor.text();
        let chosen = editor.selected_range();
        let first = rope.offset_to_point(chosen.start).row;
        let end = rope.offset_to_point(chosen.end);
        // A selection up to the start of a line doesn't mean that line.
        let last = if end.column == 0 && end.row > first {
            end.row - 1
        } else {
            end.row
        };
        let whole = rope.to_string();
        let lines: Vec<&str> = whole.lines().collect();
        // The editor shows an empty line behind the last line break; the file
        // on the disk has none there, and a note on it would be lost at once.
        let end_of_file = lines.len().saturating_sub(1);
        let (first, last) = (first.min(end_of_file), last.min(end_of_file));
        let subject = Subject {
            lines: Anchor::of(&lines, first..last + 1),
            version: None,
            removed: None,
            file: file.clone(),
        };
        let purpose = Purpose::New {
            file,
            lines: first..last + 1,
            removed: false,
        };
        self.begin_writing(id, purpose, Some(subject), None, window, cx);
        self.notes.card = Some(Card {
            tab: id,
            side,
            row: last,
            ids: Vec::new(),
        });
    }

    /// The `+` beside a line of a comparison.
    fn note_in_comparison(
        &mut self,
        tab: u64,
        range: &DiffLineRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((compared, _)) = self.noted(tab, cx) else {
            let said =
                "This comparison has no notes: large files, pictures and submodules have none";
            self.notify(said, None, cx);
            return;
        };
        let (side, lines) = chosen_lines(range);
        let last = lines.end;
        let subject = compared.subject(side, lines.clone());
        let purpose = Purpose::New {
            file: subject.file.clone(),
            lines,
            removed: subject.removed.is_some(),
        };
        self.begin_writing(tab, purpose, Some(subject), Some((side, last)), window, cx);
    }

    // The buttons

    pub(super) fn close_these_notes(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        let book = config::notes(cx);
        let done: Vec<u64> = ids
            .into_iter()
            .filter(|id| book.close(*id, now()).is_ok())
            .collect();
        let said = match done.len() {
            0 => return,
            1 => "Closed the note".to_string(),
            count => format!("Closed {count} notes"),
        };
        if let Some(card) = &mut self.notes.card {
            card.ids.retain(|id| !done.contains(id));
            if card.ids.is_empty() && self.notes.writing.is_none() {
                self.notes.card = None;
            }
        }
        self.notes.closings += 1;
        let closing = self.notes.closings;
        self.notes.closed.insert(closing, done);
        self.notify(said, Some(Offered::ReopenNotes(closing)), cx);
    }

    pub(super) fn reopen_notes(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        let book = config::notes(cx);
        for id in ids {
            if let Err(why) = book.reopen(*id) {
                log::debug!("not opened again: {why}");
            }
        }
        cx.notify();
    }

    pub(super) fn undo_closing(&mut self, closing: u64, cx: &mut Context<Self>) {
        let ids = self.notes.closed.remove(&closing).unwrap_or_default();
        self.reopen_notes(&ids, cx);
    }

    /// The folder this window answers for.
    fn notes_folder(&self) -> Option<&Path> {
        self.project
            .as_ref()
            .map(|project| project.folder.as_path())
    }

    /// The agents that wait here, by name, and how many notes they would get.
    pub(super) fn waiting_agents(&self, cx: &App) -> Option<(String, usize)> {
        let folder = self.notes_folder()?;
        let book = config::notes(cx);
        let mut names: Vec<String> = book
            .waiters()
            .into_iter()
            .filter(|waiter| is_related(&waiter.folder, folder))
            .map(|waiter| waiter.who)
            .collect();
        names.dedup();
        (!names.is_empty()).then(|| (names.join(", "), book.ready(folder).len()))
    }

    pub(super) fn hand_over_notes(&mut self, cx: &mut Context<Self>) {
        let Some((who, _)) = self.waiting_agents(cx) else {
            self.notify("No agent waits for notes", None, cx);
            return;
        };
        let count = self
            .notes_folder()
            .map_or(0, |folder| config::notes(cx).hand_over(folder, now()));
        let said = match count {
            0 => "There is no new note to hand over".to_string(),
            1 => format!("Handed 1 note over to {who}"),
            count => format!("Handed {count} notes over to {who}"),
        };
        self.notify(said, None, cx);
    }

    /// The button that is there while an agent waits.
    pub(super) fn hand_over_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (_, count) = self.waiting_agents(cx)?;
        let label = match count {
            1 => "Hand over 1 note".to_string(),
            count => format!("Hand over {count} notes"),
        };
        let button = main_button(label, false, cx);
        Some(if count == 0 {
            inactive(button, cx)
        } else {
            button.on_click(cx.listener(|this, _, _, cx| this.hand_over_notes(cx)))
        })
    }

    // In a comparison

    /// A comparison with its notes; `None` for those that have none.
    pub(super) fn noted(&self, tab: u64, cx: &App) -> Option<(Rc<Compared>, Rc<Spots>)> {
        let book = config::notes(cx);
        let content = &self.tab(tab)?.content;
        if let Content::Versions(versions) = content {
            return versions.noted(book.version(), &book.notes());
        }
        let diff = self.tab(tab)?.diff()?;
        let commit = self
            .repository_at(&diff.root)
            .and_then(|repository| repository.status.as_ref()?.commit.clone());
        diff.noted(book.version(), &book.notes(), commit)
    }

    /// A comparison with the notes below their lines, and a `+` between the
    /// numbers and the text of every line, which writes one. The view would
    /// have its own over the beginning of the text.
    pub(super) fn with_notes(
        &self,
        tab: u64,
        state: &Entity<DiffState>,
        texts: Diff,
        cx: &mut Context<Self>,
    ) -> Diff {
        let Some((compared, spots)) = self.noted(tab, cx) else {
            return texts;
        };
        let view = state.read(cx);
        let tops = [DiffSide::Original, DiffSide::Modified]
            .map(|side| view.top_visible_line(side).map(|top| top.line()));
        let markers: Vec<DiffGutterMarker> = compared
            .lines_for_plus(tops)
            .into_iter()
            .map(|(side, line)| {
                let id = (side_name(side), line as u64);
                let position = DiffLinePosition::new(compared.name.clone(), side, line);
                DiffGutterMarker::new(id, position).with_label("Add a note")
            })
            .collect();
        let place =
            |side: DiffSide, line: usize| DiffLinePosition::new(compared.name.clone(), side, line);
        let mut annotations: Vec<DiffAnnotation> = spots
            .shown
            .iter()
            .map(|spot| DiffAnnotation::line((NOTE, spot.id), place(spot.side, spot.line)))
            .collect();
        let writing = self.notes.writing.as_ref();
        if let Some((side, line)) = writing
            .filter(|writing| writing.tab == tab)
            .and_then(|writing| writing.below)
        {
            annotations.push(DiffAnnotation::line(FIELD, place(side, line)));
        }
        let (view, adding) = (cx.weak_entity(), cx.weak_entity());
        let (state, noted) = (state.clone(), spots.clone());
        texts
            .gutter_markers(markers)
            .render_gutter_marker(move |marker, _, cx| {
                let selected = state.read(cx).selected_lines();
                let position = marker.position();
                let has_note = noted
                    .shown
                    .iter()
                    .any(|spot| spot.side == position.side() && spot.line == position.line());
                let is_last = is_end(selected.as_ref(), position);
                let range = selected
                    .filter(|range| covers(range, position))
                    .unwrap_or_else(|| {
                        let line = position.line();
                        DiffLineRange::new(position.path().clone(), position.side(), line, line)
                    });
                let adding = adding.clone();
                plus(marker, has_note, is_last, cx).on_click(move |_, window, cx| {
                    let _ = adding.update(cx, |this, cx| {
                        this.note_in_comparison(tab, &range, window, cx);
                    });
                })
            })
            .annotations(annotations)
            .render_annotation(move |annotation, window, cx| {
                let drawn = view.update(cx, |this, cx| match annotation.id() {
                    ElementId::NamedInteger(_, id) => {
                        let place = spots.shown.iter().find(|spot| spot.id == *id);
                        let place = place.map_or(Place::Gone(None), |spot| spot.place.clone());
                        this.note_view(*id, &place, tab, window, cx)
                    }
                    _ => this.field_view(window, cx),
                });
                drawn.ok().flatten().unwrap_or_else(div)
            })
    }

    /// Tells of notes a comparison has no line for.
    pub(super) fn lost_notes(&self, tab: u64, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (_, spots) = self.noted(tab, cx)?;
        let label = match spots.lost {
            0 => return None,
            1 => "1 note without its line".to_string(),
            count => format!("{count} notes without their lines"),
        };
        let button = text_button(label, cx);
        Some(button.on_click(cx.listener(|this, _, window, cx| this.show_notes(window, cx))))
    }

    // How a note looks

    /// The field with its button.
    pub(super) fn field_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let writing = self.notes.writing.as_ref()?;
        let p = palette(cx);
        let input = writing.input.read(cx);
        let focused = input.focus_handle(cx).is_focused(window);
        let is_empty = input.value().trim().is_empty();
        let label = match writing.purpose {
            Purpose::New { .. } => "Add note",
            Purpose::Answer(_) => "Answer",
            Purpose::Reword(_) => "Keep the change",
        };
        let keep = main_button(label, false, cx);
        let keep = if is_empty {
            inactive(keep, cx)
        } else {
            keep.on_click(cx.listener(|this, _, window, cx| this.keep_writing(window, cx)))
        };
        let cancel = text_button("Cancel", cx).on_click(cx.listener(|this, _, window, cx| {
            this.close_notes(window, cx);
        }));
        let keys = if cfg!(target_os = "macos") {
            "Cmd+Enter"
        } else {
            "Ctrl+Enter"
        };
        Some(
            div()
                .w_full()
                .max_w(u(640.))
                .font_family(".SystemUIFont")
                .text_size(u(12.))
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(
                    div()
                        .debug_selector(|| FIELD.into())
                        .rounded(CONTROL)
                        .border_1()
                        .border_color(hsla(if focused { p.accent } else { p.line }))
                        .bg(hsla(p.bg))
                        .child(
                            Textarea::new(&writing.input)
                                .appearance(false)
                                .bordered(false)
                                .text_size(u(12.)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(6.))
                        .child(keep)
                        .child(cancel)
                        .child(
                            div()
                                .text_size(u(11.))
                                .text_color(hsla(p.muted))
                                .child(keys),
                        ),
                ),
        )
    }

    /// A note with its answers. A fixed one is a single line until it is
    /// clicked.
    pub(super) fn note_view(
        &self,
        id: u64,
        place: &Place,
        tab: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let notes = config::notes(cx).notes();
        let note = notes.iter().find(|note| note.id == id)?;
        let p = palette(cx);
        let writing = self
            .notes
            .writing
            .as_ref()
            .filter(|writing| writing.tab == tab);
        let is_reworded = writing.is_some_and(|w| w.purpose == Purpose::Reword(id));
        let is_answered = writing.is_some_and(|w| w.purpose == Purpose::Answer(id));
        let is_fixed = matches!(note.state, State::Fixed { .. });
        let is_folded = is_fixed && !is_answered && !self.notes.unfolded.contains(&id);
        let frame = div()
            .debug_selector(move || format!("note.{id}"))
            .w_full()
            .max_w(u(760.))
            .font_family(".SystemUIFont")
            .text_size(u(12.))
            .text_color(hsla(p.text))
            .flex()
            .flex_col()
            .gap(u(6.));
        let head = self.note_head(note, place, is_folded, tab, cx);
        if is_folded {
            return Some(frame.child(head));
        }
        let words = if is_reworded {
            self.field_view(window, cx)
        } else {
            Some(div().w_full().child(note.text.clone()))
        };
        let quote = (!matches!(place, Place::Same(_))).then(|| quoted(note, cx));
        let answers = note.answers.iter().map(|answer| {
            let who = answer.by.clone().unwrap_or_else(|| "Answer".into());
            div()
                .w_full()
                .pt(u(6.))
                .border_t_1()
                .border_color(hsla(p.line))
                .child(
                    div()
                        .text_size(u(11.))
                        .text_color(hsla(p.muted))
                        .child(format!("{who}, {}", age(answer.at))),
                )
                .child(answer.text.clone())
        });
        Some(
            frame
                .child(head)
                .children(quote)
                .children(words)
                .children(answers)
                .children(is_answered.then(|| self.field_view(window, cx)).flatten()),
        )
    }

    /// Who wrote it and when, how far it is, and the buttons.
    fn note_head(
        &self,
        note: &Note,
        place: &Place,
        is_folded: bool,
        tab: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let id = note.id;
        let who = note.by.clone().unwrap_or_else(|| "Note".into());
        let is_fixed = matches!(note.state, State::Fixed { .. });
        let act = |label: &'static str, name: &'static str, cx: &App| {
            link(format!("{name}.{id}"), label, cx).text_size(u(11.))
        };
        let is_mine = note.by.is_none() && note.state == State::New;
        let mut writes = Vec::new();
        if is_mine && note.answers.is_empty() {
            writes.push(("Edit", "note.edit", Purpose::Reword(id)));
        }
        if !is_folded {
            writes.push(("Answer", "note.answer", Purpose::Answer(id)));
        }
        let writes: Vec<Stateful<Div>> = writes
            .into_iter()
            .map(|(label, name, purpose)| {
                act(label, name, cx).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.begin_writing(tab, purpose.clone(), None, None, window, cx);
                    },
                ))
            })
            .collect();
        let close = act("Close", "note.close", cx).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.close_these_notes(vec![id], cx);
            },
        ));
        let first_line = note.text.lines().next().unwrap_or_default().to_string();
        div()
            .id(("note.head", id))
            .debug_selector(move || format!("note.head.{id}"))
            .w_full()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(if is_fixed {
                drawing("check", 12., hsla(p.add))
            } else {
                drawing("note", 12., hsla(p.muted))
            })
            .when(is_fixed, |head| {
                head.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.notes.unfolded.remove(&id) {
                            this.notes.unfolded.insert(id);
                        }
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex_none()
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child(format!("{who}, {}", age(note.written))),
            )
            .children(state_said(&note.state).map(|said| {
                div()
                    .flex_none()
                    .debug_selector(move || format!("note.state.{id}"))
                    .text_size(u(11.))
                    .text_color(hsla(if is_fixed { p.add } else { p.muted }))
                    .child(said)
            }))
            .children(place_said(note, place).map(|said| {
                div()
                    .flex_none()
                    .debug_selector(move || format!("note.place.{id}"))
                    .text_size(u(11.))
                    .text_color(hsla(p.change))
                    .child(said)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(is_folded, |rest| rest.child(first_line)),
            )
            .children(writes)
            .child(close)
    }
}

fn side_name(side: DiffSide) -> &'static str {
    if side == DiffSide::Original {
        "old"
    } else {
        "new"
    }
}

/// Whether chosen lines take in a line.
fn covers(range: &DiffLineRange, position: &DiffLinePosition) -> bool {
    let (side, lines) = chosen_lines(range);
    side == position.side() && lines.contains(&(position.line() - 1))
}

/// Whether a line is the last of the chosen ones: its `+` is always seen.
fn is_end(range: Option<&DiffLineRange>, position: &DiffLinePosition) -> bool {
    range.is_some_and(|range| {
        let (side, lines) = chosen_lines(range);
        side == position.side() && lines.len() > 1 && lines.end == position.line()
    })
}

/// The button between the number and the text of a line: the mark of its
/// notes, and the `+` when the pointer is over the line.
fn plus(marker: &DiffGutterMarker, has_note: bool, is_end: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let position = marker.position();
    let selector = format!(
        "note.plus.{}.{}",
        side_name(position.side()),
        position.line()
    );
    let add = drawing("plus", 14., hsla(p.text));
    let add = if is_end {
        add
    } else {
        add.opacity(0.)
            .group_hover("diff-line", |add| add.opacity(1.))
    };
    let mark = (has_note && !is_end).then(|| {
        let name = format!(
            "note.has.{}.{}",
            side_name(position.side()),
            position.line()
        );
        div()
            .absolute()
            .debug_selector(move || name)
            .group_hover("diff-line", |mark| mark.opacity(0.))
            .child(drawing("note", 14., hsla(p.muted)))
    });
    div()
        .id(marker.id().clone())
        .debug_selector(move || selector)
        .relative()
        .size(u(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(p.hover()))
        .tooltip(super::controls::hint(marker.label().clone()))
        .children(mark)
        .child(add)
}

/// The side and the lines, from 0, that chosen lines of a comparison are. Lines
/// can be chosen upwards; those that begin on one side and end on the other are
/// the one they end on.
pub(super) fn chosen_lines(range: &DiffLineRange) -> (DiffSide, Range<usize>) {
    let side = range.end_side();
    if range.side() != side {
        return (side, range.end() - 1..range.end());
    }
    let (first, last) = (
        range.start().min(range.end()),
        range.start().max(range.end()),
    );
    (side, first - 1..last)
}

/// How far a note is; a new one needs no words.
pub(super) fn state_said(state: &State) -> Option<String> {
    match state {
        State::New => None,
        State::Given { to, .. } => Some(format!("given to {to}")),
        State::Fixed { by, .. } => Some(format!("fixed by {by}")),
        State::Closed { .. } => Some("closed".into()),
    }
}

/// What became of the lines, when they are other ones.
pub(super) fn place_said(note: &Note, place: &Place) -> Option<&'static str> {
    let one = note.quote().len() < 2;
    match place {
        Place::Same(_) => None,
        _ if note.removed.is_some() => Some("on what was removed"),
        Place::Changed(_) if one => Some("the line has changed"),
        Place::Changed(_) => Some("the lines have changed"),
        Place::Gone(_) if one => Some("the line is gone"),
        Place::Gone(_) => Some("the lines are gone"),
    }
}

/// What the note was written about.
fn quoted(note: &Note, cx: &App) -> Div {
    let p = palette(cx);
    let lines = note.quote();
    let more = lines.len().saturating_sub(QUOTED);
    div()
        .w_full()
        .overflow_hidden()
        .debug_selector(|| "note.quote".into())
        .font_family(mono(cx))
        .text_size(u(11.))
        .text_color(hsla(p.muted))
        .children(lines.iter().take(QUOTED).map(|line| {
            div()
                .whitespace_nowrap()
                .truncate()
                .child(line.replace('\t', "    "))
        }))
        .when(more > 0, |quote| {
            quote.child(format!("and {more} lines more"))
        })
}
