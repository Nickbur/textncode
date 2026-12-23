//! Replacing in the files of the project (spec 6.2). Open files are changed in
//! their tabs, where it can be undone; the rest is written to the disk, and
//! what was there is kept for "Undo".

use super::Workbench;
use super::notices::Offered;
use crate::files::disk::{self, Kept, Stamp, WHOLE};
use crate::files::{counted, logged, name_of};
use crate::git::job::Job;
use crate::huge::document::Text;
use crate::huge::pieces::Change;
use crate::huge::source::Original;
use crate::huge::{save, search};
use crate::text::encoding::{self, Charset};
use crate::text::matcher::{self, Query};
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// What a replace has done so far.
#[derive(Default)]
struct Done {
    places: usize,
    files: usize,
    failed: Vec<String>,
    before: Vec<(PathBuf, Kept)>,
}

/// What became of a large file.
enum Large {
    Nothing,
    /// For the tab it is open in.
    Open(Vec<Change>, Text),
    Written(usize, Kept),
    Stopped,
}

impl Workbench {
    pub(super) fn replace_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_search(cx);
        let query = self.search.asked(cx);
        let Ok(compiled) = query.compile() else {
            return;
        };
        let with = self.search.with.read(cx).value().to_string();
        let paths: Vec<PathBuf> = self.search.found.iter().map(|f| f.path.clone()).collect();
        let (mut done, mut large) = (Done::default(), Vec::new());
        for path in paths {
            let open = self
                .text_tabs()
                .find(|text| text.path.as_ref() == Some(&path))
                .map(|text| (text.editor.clone(), text.text(cx)));
            if let Some((editor, text)) = open {
                let (new, count) =
                    matcher::replace_all(&query, &compiled, &text, 0..text.len(), &with);
                if count > 0 {
                    done.places += count;
                    done.files += 1;
                    editor.update(cx, |editor, cx| {
                        let position = editor.cursor_position();
                        editor.replace_all(new, window, cx);
                        editor.set_cursor_position(position, window, cx);
                    });
                }
                continue;
            }
            let is_large = Stamp::of(&path).is_some_and(|stamp| stamp.size > WHOLE);
            if is_large || self.open_far(&path).is_some() {
                large.push(path);
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                done.failed.push(name_of(&path));
                continue;
            };
            // It became a file that isn't text since it was searched.
            if encoding::is_binary(&bytes) {
                done.failed.push(name_of(&path));
                continue;
            }
            let decoded = encoding::decode(&bytes, Charset::UTF8);
            let text = &decoded.text;
            let (new, count) = matcher::replace_all(&query, &compiled, text, 0..text.len(), &with);
            if count == 0 {
                continue;
            }
            // A file with bytes that can't be read would lose them.
            if decoded.lossy || disk::save(&path, &new, decoded.format).is_err() {
                done.failed.push(name_of(&path));
                continue;
            }
            done.places += count;
            done.files += 1;
            done.before.push((path, Kept::Bytes(bytes)));
        }
        if large.is_empty() {
            self.tell_replaced(done, cx);
        } else {
            self.replace_in_large(large, query, with, done, cx);
        }
    }

    /// The tab a large file is open in.
    fn open_far(&self, path: &Path) -> Option<u64> {
        self.tabs()
            .find(|tab| tab.huge_tab().is_some() && tab.path() == Some(path))
            .map(|tab| tab.id)
    }

    /// Large files are written one after the other in the background.
    fn replace_in_large(
        &mut self,
        paths: Vec<PathBuf>,
        query: Query,
        with: String,
        mut done: Done,
        cx: &mut Context<Self>,
    ) {
        let job = self.begin_working("Replacing in large files", cx);
        cx.spawn(async move |this, cx| {
            for path in paths {
                let open = this.read_with(cx, |this, cx| {
                    let id = this.open_far(&path)?;
                    let document = &this.huge_tab(id)?.editor.read(cx).document;
                    Some((id, document.text().clone(), document.version()))
                });
                let Ok(open) = open else {
                    return;
                };
                let text = open.as_ref().map(|open| open.1.clone());
                let replacing = cx.background_spawn({
                    let (job, path) = (job.clone(), path.clone());
                    let (query, with) = (query.clone(), with.clone());
                    async move { replace_large(&path, text, &query, &with, &job) }
                });
                let replaced = replacing.await;
                let goes_on = this.update(cx, |this, cx| match replaced {
                    Ok(Large::Nothing) => true,
                    Ok(Large::Open(changes, text)) => {
                        let count = changes.len();
                        let is_in = open.as_ref().is_some_and(|(id, _, version)| {
                            this.put_into_tab(*id, *version, changes, text, cx)
                        });
                        if is_in {
                            done.places += count;
                            done.files += 1;
                        } else {
                            done.failed.push(name_of(&path));
                        }
                        true
                    }
                    Ok(Large::Written(count, before)) => {
                        done.places += count;
                        done.files += 1;
                        done.before.push((path, before));
                        true
                    }
                    Ok(Large::Stopped) => false,
                    Err(e) => {
                        log::warn!("cannot replace in {}: {e}", logged(&path));
                        done.failed.push(name_of(&path));
                        true
                    }
                });
                if !goes_on.unwrap_or(false) {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.done_working(&job, cx);
                this.tell_replaced(done, cx);
            });
        })
        .detach();
    }

    /// `false` when the text was changed meanwhile.
    fn put_into_tab(
        &mut self,
        id: u64,
        version: u64,
        changes: Vec<Change>,
        text: Text,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.huge_tab(id).map(|huge| huge.editor.clone()) else {
            return false;
        };
        editor.update(cx, |editor, cx| {
            // A tab that read its file anew begins at version 0 again.
            let is_same = editor.document.version() == version
                && std::sync::Arc::ptr_eq(editor.text().original(), text.original())
                && !editor.is_locked;
            if is_same {
                editor.adopt(changes, text, cx);
            }
            is_same
        })
    }

    fn tell_replaced(&mut self, done: Done, cx: &mut Context<Self>) {
        let undo = (!done.before.is_empty()).then_some(Offered::UndoReplace);
        self.search.replaced = done.before;
        let mut said = format!(
            "Replaced in {} of {}",
            counted(done.places, "place", "places"),
            counted(done.files, "file", "files")
        );
        if !done.failed.is_empty() {
            said = format!("{said}; not changed: {}", done.failed.join(", "));
        }
        self.notify(said, undo, cx);
        self.search_soon(Duration::ZERO, cx);
        self.reread_files(cx);
        self.look(cx);
    }

    pub(super) fn undo_replace(&mut self, cx: &mut Context<Self>) {
        for (path, kept) in std::mem::take(&mut self.search.replaced) {
            if let Err(e) = kept.put_back(&path) {
                log::warn!("cannot put {} back: {e:?}", logged(&path));
            }
        }
        self.reread_files(cx);
        self.search_soon(Duration::ZERO, cx);
        self.look(cx);
    }
}

/// `open` is the text of a tab, which gets the changes and not the disk.
fn replace_large(
    path: &Path,
    open: Option<Text>,
    query: &Query,
    with: &str,
    job: &Arc<Job>,
) -> std::io::Result<Large> {
    let is_open = open.is_some();
    let text = match open {
        Some(text) => text,
        None => {
            let original = Original::open(path, None, Charset::UTF8)?;
            Text::new(Arc::new(original), Arc::default())
        }
    };
    let text = text.finished()?;
    if text.original().is_lossy() && !is_open {
        return Err(std::io::Error::other("some bytes mean nothing"));
    }
    // Looking is the first half of the work, writing the second one.
    let length = text.len() * (2 - u64::from(is_open));
    let found = search::replacements(&text, query, 0..text.len(), with, |reached| {
        job.reach(reached, length);
        !job.is_stopped()
    })?;
    let Some(changes) = found else {
        return Ok(Large::Stopped);
    };
    if changes.is_empty() {
        return Ok(Large::Nothing);
    }
    let new = text.changed(&changes);
    if is_open {
        return Ok(Large::Open(changes, new));
    }
    let before = Kept::of(path);
    let format = text.original().format();
    let written = save::save(&new, path, format, &mut |done| {
        job.reach(text.len() + done, length);
        !job.is_stopped()
    });
    match written {
        Ok(_) => Ok(Large::Written(changes.len(), before)),
        Err(save::Failure::Stopped) => Ok(Large::Stopped),
        Err(save::Failure::Save(e)) => Err(std::io::Error::other(format!("{e:?}"))),
    }
}
