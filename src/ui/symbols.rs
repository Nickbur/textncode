//! The list behind `#`: what all files of the project define (spec 6.3).

use super::Workbench;
use super::palette::{Choice, Item, Offer, ROWS};
use super::project::under;
use crate::files::symbols::Index;
use crate::text::fuzzy;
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

    pub(super) fn project_symbol_items(&self, query: &str) -> Vec<Item> {
        let Some(project) = self.project.as_ref().filter(|_| !query.trim().is_empty()) else {
            return Vec::new();
        };
        let symbols = project.symbols.index.all();
        fuzzy::rank(query, symbols.iter().map(|(_, symbol)| &*symbol.name), ROWS)
            .into_iter()
            .map(|(index, fit)| {
                let (file, symbol) = symbols[index];
                let place = Choice::Place(under(&project.folder, file), symbol.line as usize);
                Item::new(&*symbol.name, place)
                    .at(&fit.at)
                    .note(format!("{} in {file}", symbol.kind))
            })
            .collect()
    }

    /// Why the list is empty.
    pub(super) fn no_symbols(&self, query: &str) -> &'static str {
        match &self.project {
            None => "Open a folder to find what its files define",
            Some(project) if project.symbols.read.is_none() => "Reading the files...",
            Some(_) if query == "#" => "Type a part of a name",
            Some(_) => "Nothing fits",
        }
    }
}
