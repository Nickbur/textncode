//! The list behind `#`: what all files of the project define (spec 6.3).

use super::Workbench;
use super::palette::{Choice, Item, Offer, Rows};
use super::project::under;
use crate::files::symbols::{Index, Symbol};
use crate::text::fuzzy::{self, Fit};
use gpui_kit::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a reading counts as fresh while the list is open.
const FRESH: Duration = Duration::from_secs(10);

/// The symbols of a project as they were read last.
#[derive(Default)]
pub(crate) struct Known {
    index: Arc<Index>,
    read: Option<Instant>,
    reading: bool,
}

impl Known {
    /// Whether the files were read, now or a moment ago.
    pub fn is_read(&self) -> bool {
        !self.reading && self.read.is_some()
    }

    pub fn index(&self) -> &Index {
        &self.index
    }
}

impl Workbench {
    /// Look for files that changed since the last time. The old names stay in
    /// the list meanwhile.
    pub(super) fn read_project_symbols(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.project else {
            return;
        };
        let known = &mut project.symbols;
        let is_fresh = known.read.is_some_and(|read| read.elapsed() < FRESH);
        if known.reading || is_fresh {
            return;
        }
        known.reading = true;
        let (folder, files, index) = (
            project.folder.clone(),
            project.files.clone(),
            known.index.clone(),
        );
        let reading = cx.background_spawn({
            let folder = folder.clone();
            async move { index.refreshed(&folder, &files) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let index = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(project) = this.project.as_mut().filter(|p| p.folder == folder) else {
                    return;
                };
                project.symbols = Known {
                    index: Arc::new(index),
                    read: Some(Instant::now()),
                    reading: false,
                };
                if this.offers(Offer::ProjectSymbols) {
                    this.fill_palette(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn project_symbol_rows(&self, query: &str) -> Rows {
        let Some(project) = &self.project else {
            return Rows::Items(Vec::new());
        };
        let index = project.symbols.index.clone();
        let symbols = index.all();
        let fits = fuzzy::rank(query, symbols.iter().map(|(_, symbol)| &*symbol.name));
        Rows::Symbols(index, fits)
    }

    pub(super) fn project_symbol(
        &self,
        (file, symbol): (&str, &Symbol),
        fit: &Fit,
    ) -> Option<Item> {
        let folder = &self.project.as_ref()?.folder;
        let place = Choice::Place(under(folder, file), symbol.line as usize);
        let item = Item::new(&*symbol.name, place).at(&fit.at);
        Some(item.note(format!("{} in {file}", symbol.kind)))
    }

    /// Why the list is empty.
    pub(super) fn no_symbols(&self, query: &str) -> &'static str {
        match &self.project {
            None => "Open a folder to find what its files define",
            Some(project) if project.symbols.read.is_none() => "Reading the files...",
            Some(_) if query == "#" => "No symbols in this project",
            Some(_) => "Nothing fits",
        }
    }
}
