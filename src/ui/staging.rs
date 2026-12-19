//! What the debug scenarios and the window tests do by hand: type, choose a
//! row, change a file behind the window's back.

use super::act::Act;
use super::dialogs::Dialog;
use super::history_filter::Narrow;
use super::huge_tab::Place;
use super::tabs::Content;
use super::{Section, Workbench};
use crate::git::log::Period;
use gpui_kit::component::input::{InputState, Position};
use gpui_kit::*;

impl Workbench {
    pub(crate) fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar || self.section != section {
            self.show_section(section, window, cx);
        }
    }

    /// Put the caret at a line and a column, both from 0.
    pub(crate) fn put_caret(
        &mut self,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(huge) = self.huge_mut() {
            let column = u64::from(column);
            let place = Place {
                line: u64::from(line),
                columns: column..column,
                top: None,
            };
            huge.go_to(place, cx);
        }
        if let Some(editor) = self.text().map(|tab| tab.editor.clone()) {
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(Position::new(line, column), window, cx);
            });
        }
    }

    pub(crate) fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(huge) = self.huge() {
            huge.editor
                .clone()
                .update(cx, |editor, cx| editor.type_letters(text, cx));
        }
        if let Some(editor) = self.text().map(|tab| tab.editor.clone()) {
            let text = text.to_string();
            editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        }
    }

    fn fill(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        // Replacing is typing: the window hears of it.
        input.update(cx, |input, cx| input.replace_all(text, window, cx));
    }

    pub(crate) fn type_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        Self::fill(&self.find.query.clone(), text, window, cx);
    }

    pub(crate) fn type_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        Self::fill(&self.search.query.clone(), text, window, cx);
    }

    /// Look for several words one after the other, and leave the field empty.
    pub(crate) fn search_before(
        &mut self,
        queries: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for query in queries {
            self.type_search(query, window, cx);
            self.remember_search(cx);
        }
        self.type_search("", window, cx);
    }

    pub(crate) fn filter_graph(&mut self, path: &str, days: i32, cx: &mut Context<Self>) {
        self.narrow_history(Narrow::Path(Some(path.into())), cx);
        self.narrow_history(Narrow::Time(Some(Period::Days(days))), cx);
    }

    /// The list of an interactive rebase.
    pub(crate) fn rearrange(&mut self, onto: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.act(Act::RebaseAsking(onto.into()), window, cx);
    }

    pub(crate) fn tag_head(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.act(Act::TagAt("HEAD".into()), window, cx);
        if let Some(Dialog::Name(naming)) = &self.dialog {
            let input = naming.input.clone();
            let name = name.to_string();
            input.update(cx, |input, cx| input.set_value(name, window, cx));
        }
    }

    /// A push that stands still at a third of the way.
    pub(crate) fn seem_to_push(&mut self, cx: &mut Context<Self>) {
        let job = self.begin_working("Pushing", cx);
        job.begin(&["push"]);
        job.hear("Writing objects:  34% (34/100)\r");
    }

    /// A rebase that waits where its list says so.
    pub(crate) fn stop_in_a_rebase(&mut self, cx: &mut Context<Self>) {
        let root = self.root();
        let editor = if cfg!(windows) {
            "sed -i 's/^pick/edit/'"
        } else {
            "perl -pi -e 's/^pick/edit/'"
        };
        let ended = std::process::Command::new("git")
            .args(["rebase", "--interactive", "HEAD~4"])
            .env("GIT_SEQUENCE_EDITOR", editor)
            .current_dir(&root)
            .output();
        if let Err(e) = ended {
            log::error!("no rebase: {e}");
        }
        self.look_at(vec![root], cx);
    }

    pub(crate) fn type_in_palette(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(query) = self.palette.as_ref().map(|view| view.query.clone()) {
            Self::fill(&query, text, window, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn type_in_history(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = self.active_tab().and_then(|tab| match &tab.content {
            Content::History(history) => Some(history.words.clone()),
            _ => None,
        });
        if let Some(words) = words {
            Self::fill(&words, text, window, cx);
        }
    }

    /// Choose a commit of the open history by its place from the top.
    pub(crate) fn choose_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((id, hash)) = self.active_tab().and_then(|tab| match &tab.content {
            Content::History(history) => Some((tab.id, history.commits.get(index)?.hash.clone())),
            _ => None,
        }) else {
            return;
        };
        self.choose_commit(id, &hash, false, cx);
    }

    pub(crate) fn merge_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self
            .status()
            .and_then(|status| status.conflicts.first())
            .map(|entry| entry.name.clone());
        if let Some(name) = first {
            self.act(Act::Merge(name), window, cx);
        }
    }

    /// Another program adds a line to the open file.
    pub(crate) fn touch_outside(&mut self, line: &str, cx: &mut Context<Self>) {
        let Some(path) = self.text().and_then(|tab| tab.path.clone()) else {
            return;
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if let Err(e) = std::fs::write(&path, text + line) {
            log::warn!("cannot write {}: {e}", path.display());
        }
        self.reread_files(cx);
    }

    pub(crate) fn lose_outside(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.text().and_then(|tab| tab.path.clone()) {
            let _ = std::fs::remove_file(path);
        }
        self.reread_files(cx);
    }

    /// git refuses to switch: the changed file differs on the other branch.
    pub(crate) fn switch_into_trouble(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(Act::Switch("rework/store".into()), window, cx);
    }

    /// git refuses to merge over the same file and says so.
    pub(crate) fn merge_into_trouble(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(Act::MergeBranch("rework/store".into()), window, cx);
    }
}
