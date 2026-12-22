//! From a name to the place where it is defined, and to all places that use it
//! (spec 6.4). Names are all there is to go by: two things of one name are both
//! offered, and no language server has to be installed.

use super::palette::{Choice, Item, Offer};
use super::search_view::Asked;
use super::tabs::Target;
use super::text_tab::TextTab;
use super::{Workbench, editing};
use crate::files::name_of;
use crate::text::language::Language;
use crate::text::words::is_part;
use gpui_kit::base::input::DefinitionProvider;
use gpui_kit::component::input::{EditorState, Rope, RopeExt as _};
use gpui_kit::*;
use regex::Regex;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// How often it is looked whether the files of the project are read, and for
/// how long.
const LOOK: Duration = Duration::from_millis(40);
const PATIENCE: usize = 250;

/// A place where a name is defined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Definition {
    /// `None` for the text itself, which may have no file.
    pub path: Option<PathBuf>,
    /// From 0.
    pub line: usize,
    pub kind: String,
}

/// The word around the caret, or right before it.
fn word_around(text: &str, caret: usize) -> Option<Range<usize>> {
    let start = text[..caret].rfind(|c| !is_part(c)).map_or(0, |at| {
        at + text[at..].chars().next().map_or(1, char::len_utf8)
    });
    let end = text[caret..]
        .find(|c| !is_part(c))
        .map_or(text.len(), |at| caret + at);
    let is_name = text[start..end].starts_with(|c: char| !c.is_numeric());
    (start < end && is_name).then_some(start..end)
}

/// The nearest line above that brings a name into being inside a function: a
/// variable, or a parameter in the head of the function.
fn local(text: &str, word: &str, line: usize) -> Option<usize> {
    let name = regex::escape(word);
    let pattern = format!(
        r"(?x)\b(?:let|const|var|val|auto|for|foreach|using|local|my)\b[^=;]*?(?:\b|\$){name}\b
        |\b(?:fn|function|func|fun|def|sub)\b[^(]*\([^)]*(?:\b|\$){name}\b
        |[(,]\s*(?:\w+\s+)?{name}\b[^()]*\)\s*(?::[^=]*)?=>
        |\b{name}\s*(?::=|=>)
        |^\s*\$?{name}\s*=[^=]"
    );
    let pattern = Regex::new(&pattern).ok()?;
    let rows: Vec<&str> = text.lines().take(line + 1).collect();
    rows.iter().rposition(|row| pattern.is_match(row))
}

/// Which of two files is the more likely one: one of the same kind.
fn is_kin(a: &Path, language: &Language) -> bool {
    crate::text::language::of(Some(a), "", "").id == language.id
}

/// Where the text itself defines a name: its symbols, or a variable near the
/// line that hides the ones from outside.
fn in_text(text: &str, language: &Language, name: &str, line: usize) -> Vec<Definition> {
    let place = |line, kind| Definition {
        path: None,
        line,
        kind,
    };
    let own: Vec<Definition> = crate::text::outline::of(text, language)
        .into_iter()
        .filter(|symbol| symbol.name.trim_start_matches('#') == name)
        .map(|symbol| place(symbol.line, symbol.kind))
        .collect();
    if !own.is_empty() {
        return own;
    }
    let here = local(text, name, line).map(|line| place(line, "here".into()));
    here.into_iter().collect()
}

/// Where the names of an open file lead with Ctrl and the mouse.
struct Leads(WeakEntity<Workbench>, WeakEntity<EditorState>);

impl DefinitionProvider for Leads {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let line = text.offset_to_point(offset).row;
        let (row, start) = (
            text.slice_line(line).to_string(),
            text.line_start_offset(line),
        );
        let Some(word) = word_around(&row, (offset - start).min(row.len())) else {
            return Task::ready(Ok(Vec::new()));
        };
        let range = lsp_types::Range {
            start: text.offset_to_position(start + word.start),
            end: text.offset_to_position(start + word.end),
        };
        let name = row[word].to_string();
        let whole = text.clone();
        let (view, editor) = (self.0.clone(), self.1.clone());
        window.spawn(cx, async move |cx| {
            // The mouse asks at every letter it passes; the next question
            // drops this one.
            cx.background_executor().timer(LOOK).await;
            let _ = view.update_in(cx, |this, window, cx| this.read_project_symbols(window, cx));
            for _ in 0..PATIENCE {
                if view.read_with(cx, |this, _| this.knows_symbols())? {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
            let (language, is_elsewhere) = view
                .read_with(cx, |this, _| {
                    let editor = editor.upgrade()?;
                    let tab = this.text_of_editor(&editor)?;
                    Some((tab.language, !this.elsewhere(&name, tab).is_empty()))
                })?
                .unzip();
            let is_known = is_elsewhere == Some(true)
                || match language {
                    Some(language) => {
                        let looking = cx.background_spawn(async move {
                            in_text(&whole.to_string(), language, &name, line)
                        });
                        !looking.await.is_empty()
                    }
                    None => false,
                };
            // The way itself is taken by `follow_name`, which knows all places.
            let link = is_known.then(|| lsp_types::LocationLink {
                origin_selection_range: Some(range),
                target_uri: "textncode:definition".parse().expect("a constant"),
                target_range: range,
                target_selection_range: range,
            });
            Ok(link.into_iter().collect())
        })
    }
}

impl Workbench {
    /// Let the names of a text lead to where they are defined.
    pub(super) fn lead_names(editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let (view, own) = (cx.weak_entity(), editor.downgrade());
        editor.update(cx, |editor, _| {
            let lsp = editor.lsp_mut();
            lsp.definition_provider = Some(Rc::new(Leads(view.clone(), own.clone())));
            lsp.show_document = Some(Rc::new(move |params, window, cx| {
                let Some(at) = params.selection else {
                    return false;
                };
                let (view, own) = (view.clone(), own.clone());
                // The editor is in the middle of the click.
                window.defer(cx, move |window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if let Some(editor) = own.upgrade() {
                            let offset = editor.read(cx).text().position_to_offset(&at.start);
                            this.follow_name(&editor, offset, window, cx);
                        }
                    });
                });
                true
            }));
        });
    }

    pub(super) fn knows_symbols(&self) -> bool {
        self.project
            .as_ref()
            .is_none_or(|project| project.symbols.is_read())
    }

    fn text_of_editor(&self, editor: &Entity<EditorState>) -> Option<&TextTab> {
        let mut texts = self.tabs().flat_map(|tab| tab.texts());
        texts
            .find(|text| text.editor == *editor)
            .map(|text| &**text)
    }

    /// Every place that defines a name, the likeliest ones first.
    fn defined_as(
        &self,
        name: &str,
        line: usize,
        editor: &Entity<EditorState>,
        cx: &App,
    ) -> Vec<Definition> {
        let Some(tab) = self.text_of_editor(editor) else {
            return Vec::new();
        };
        // The text at hand goes before what was read from its file.
        let mut found = in_text(&tab.text(cx), tab.language, name, line);
        found.extend(self.elsewhere(name, tab));
        found
    }

    /// The other files of the project that define a name.
    fn elsewhere(&self, name: &str, tab: &TextTab) -> Vec<Definition> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let mut others: Vec<Definition> = project
            .symbols
            .index()
            .named(name)
            .into_iter()
            .map(|(file, symbol)| Definition {
                path: Some(super::project::under(&project.folder, file)),
                line: symbol.line as usize,
                kind: symbol.kind.to_string(),
            })
            .filter(|other| other.path != tab.path)
            .collect();
        // Those of the same repository and language stand first.
        let root = tab.path.as_deref().and_then(|path| self.git_of(path));
        let root = root.map(|git| git.root.clone());
        others.sort_by_cached_key(|other| {
            let path = other.path.as_deref().unwrap_or(Path::new(""));
            let is_near = root.as_ref().is_some_and(|root| path.starts_with(root));
            (!is_near, !is_kin(path, tab.language))
        });
        others
    }

    /// `F12`: to the definition of the name at the caret.
    pub(super) fn go_to_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.text().map(|text| text.editor.clone()) else {
            self.notify("Put the caret on a name in a file first", None, cx);
            return;
        };
        self.read_project_symbols(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..PATIENCE {
                if this
                    .read_with(cx, |this, _| this.knows_symbols())
                    .unwrap_or(true)
                {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let offset = editor.read(cx).cursor();
                this.follow_name(&editor, offset, window, cx);
            });
        })
        .detach();
    }

    /// Go where the name at a place is defined, or choose among several. From
    /// the definition itself one goes on to the uses.
    fn follow_name(
        &mut self,
        editor: &Entity<EditorState>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = editor.read(cx).text().to_string();
        let Some(word) = word_around(&text, offset.min(text.len())) else {
            self.notify("There is no name at the caret", None, cx);
            return;
        };
        let name = text[word].to_string();
        let line = editor.read(cx).text().offset_to_point(offset).row;
        let mut found = self.defined_as(&name, line, editor, cx);
        let is_here = |known: &Definition| known.path.is_none() && known.line == line;
        let stands_on_it = found.iter().any(is_here);
        found.retain(|known| !is_here(known));
        match found.as_slice() {
            [] if stands_on_it => self.find_uses_of(&name, window, cx),
            [] => self.notify(format!("Nothing here defines {name}"), None, cx),
            // A name of this very file is meant, not one of the others.
            [first, rest @ ..] if rest.is_empty() || first.path.is_none() => {
                self.go_to_definition_at(&first.clone(), &name, editor, window, cx);
            }
            _ => self.offer_definitions(&name, found, window, cx),
        }
    }

    fn go_to_definition_at(
        &mut self,
        definition: &Definition,
        name: &str,
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_spot(cx);
        self.trail.is_about_to_jump();
        let Some(path) = &definition.path else {
            editor.update(cx, |editor, cx| {
                let text = editor.text();
                let start = text.line_start_offset(definition.line);
                let row = text.slice_line(definition.line).to_string();
                let columns = column_of(&row, name);
                editor.set_selected_range(start + columns.start..start + columns.end, cx);
                editor.unfold_at(editor.cursor_position(), cx);
            });
            editing::center(editor, definition.line, cx);
            self.note_spot(cx);
            return;
        };
        let row = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.lines().nth(definition.line).map(str::to_string));
        let target = Target {
            line: definition.line,
            columns: row.map_or(0..0, |row| column_of(&row, name)),
        };
        self.open_at(&path.clone(), true, Some(target), window, cx);
    }

    fn offer_definitions(
        &mut self,
        name: &str,
        found: Vec<Definition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.project.as_ref().map(|project| project.folder.clone());
        let items = found
            .into_iter()
            .filter_map(|known| {
                let path = known.path?;
                let place = match &folder {
                    Some(folder) => crate::files::relative(folder, &path),
                    None => name_of(&path),
                };
                let note = format!("{}, line {}", known.kind, known.line + 1);
                let choice = Choice::Place(path, known.line);
                Some(Item::new(place, choice).of_file().note(note))
            })
            .collect();
        self.offer_items(Offer::Definitions, items, 0, window, cx);
        self.notify(format!("{name} is defined in several places"), None, cx);
    }

    /// `Shift+F12`: every place the name at the caret stands in.
    pub(super) fn find_uses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let word = self.text().and_then(|text| {
            let caret = text.editor.read(cx).cursor();
            let text = text.text(cx);
            word_around(&text, caret).map(|word| text[word].to_string())
        });
        match word {
            Some(word) => self.find_uses_of(&word, window, cx),
            None => self.notify("Put the caret on a name in a file first", None, cx),
        }
    }

    fn find_uses_of(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            self.notify("Open a folder to find where a name is used", None, cx);
            return;
        }
        self.search_as(Asked::whole_word(name), window, cx);
    }
}

/// Where a name stands in its line, to have it chosen there.
fn column_of(row: &str, name: &str) -> Range<usize> {
    let is_alone = |at: &usize| {
        let before = row[..*at].chars().next_back();
        let after = row[at + name.len()..].chars().next();
        !before.is_some_and(is_part) && !after.is_some_and(is_part)
    };
    let found = row.match_indices(name).map(|(at, _)| at).find(is_alone);
    found.map_or(0..0, |at| at..at + name.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn the_name_at_the_caret_is_taken_whole() {
        let text = "store.save(id, 12) журнал";
        assert_eq!(word_around(text, 7), Some(6..10));
        assert_eq!(word_around(text, 10), Some(6..10), "right behind it");
        assert_eq!(word_around(text, 15), None, "a number");
        assert_eq!(word_around(text, 18), None);
        assert_eq!(&text[word_around(text, 21).unwrap()], "журнал");
    }

    #[test]
    fn variables_and_parameters_are_found_above() {
        let text = "function save(id, list) {
    const item = find(id);
    let [first, second] = list;
    for (const row of list) {
        use(row, first);
    }
    rows.map((cell) => cell.id);
    if (item == 5) {
";
        let at = |word: &str, line: usize| local(text, word, line);
        assert_eq!(at("item", 7), Some(1));
        assert_eq!(at("second", 4), Some(2));
        assert_eq!(at("row", 4), Some(3));
        assert_eq!(at("cell", 6), Some(6));
        assert_eq!(at("id", 1), Some(0));
        assert_eq!(at("nothing", 7), None);
        assert_eq!(at("item", 0), None, "it comes later");
        assert_eq!(local("$name = 1;\nuse($name);\n", "name", 1), Some(0));
        assert_eq!(local("count := 0\nuse(count)\n", "count", 1), Some(0));
    }

    #[test]
    fn a_name_is_chosen_where_it_stands_alone() {
        assert_eq!(column_of("fn save_all() { save() }", "save"), 16..20);
        assert_eq!(column_of("fn save() {", "save"), 3..7);
        assert_eq!(column_of("fn other() {", "save"), 0..0);
    }
}
