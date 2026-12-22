//! The Compare section of the rail (spec 18.1): the sides of a comparison,
//! typed, chosen or dropped, and the recent comparisons.

use super::act::Act;
use super::command::Do;
use super::controls::{button, field, icon_button, main_button};
use super::files::{Asked, ask};
use super::theme::{hsla, palette, u};
use super::{Workbench, config};
use crate::files::compare::{BASE, LEFT, RIGHT};
use crate::files::name_of;
use crate::instance::{Comparing, Waiter};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// So many comparisons are offered again.
const RECENT: usize = 10;

pub(crate) struct CompareView {
    /// The left, the right and the base.
    pub fields: [Entity<InputState>; 3],
    /// What a field stands for, as long as it has the name of that.
    loose: [Option<(Loose, String)>; 3],
    pub three: bool,
    _subscriptions: Vec<Subscription>,
}

/// The heading of a side: its name first, then the folder it is in, which
/// gives way when the room runs out; sides often differ only by their name.
pub(super) fn side_heading(path: &std::path::Path, is_base: bool, cx: &App) -> Div {
    let p = palette(cx);
    let name = if is_base {
        format!("{} (base)", name_of(path))
    } else {
        name_of(path)
    };
    let folder = path.parent().map(|parent| parent.display().to_string());
    div()
        .flex_1()
        .min_w_0()
        .px(u(10.))
        .flex()
        .gap(u(6.))
        .child(div().flex_none().text_color(hsla(p.text)).child(name))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(hsla(p.muted))
                .child(folder.unwrap_or_default()),
        )
}

/// Explorer starts the program once for every file chosen there: what comes
/// within this time is one comparison.
const TOGETHER: Duration = Duration::from_millis(500);

/// Files from Explorer that wait for the rest.
#[derive(Default)]
struct Gathered {
    paths: Vec<PathBuf>,
    /// How many launches came: only the timer of the last one finishes.
    launches: u64,
}

impl Global for Gathered {}

/// What a side of a comparison is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Given {
    /// A file or a folder.
    Path(PathBuf),
    /// A text without a file: a copy of a tab that was never saved, of an old
    /// version, or of the clipboard (spec 18.7).
    Text { name: String, text: String },
}

impl Given {
    pub fn name(&self) -> String {
        match self {
            Given::Path(path) => name_of(path),
            Given::Text { name, .. } => name.clone(),
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Given::Path(path) => Some(path),
            Given::Text { .. } => None,
        }
    }
}

/// A side of the section that is no path. It is read when the comparison
/// starts: the clipboard and the tab may have changed until then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loose {
    Clipboard,
    Tab(u64),
}

const CLIPBOARD: &str = "Clipboard";

/// A side chosen in the tree or in the menu of a tab, waiting for the other
/// one, in any window.
pub(super) struct ChosenForComparing(pub Given);

impl Global for ChosenForComparing {}

impl CompareView {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> CompareView {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Workbench>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let fields = [
            field("Left: a file or a folder", window, cx),
            field("Right: a file or a folder", window, cx),
            field("Base, for three sides", window, cx),
        ];
        let subscriptions = fields
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.compare_typed(window, cx);
                    }
                })
            })
            .collect();
        CompareView {
            fields,
            loose: [None, None, None],
            three: false,
            _subscriptions: subscriptions,
        }
    }
}

fn of_clipboard(cx: &App) -> Option<Given> {
    let text = cx.read_from_clipboard()?.text()?;
    (!text.is_empty()).then(|| Given::Text {
        name: CLIPBOARD.into(),
        text: text.replace("\r\n", "\n"),
    })
}

/// "harbor - harbor-fork" for a list of sides.
fn names_of(sides: &[PathBuf]) -> String {
    let names: Vec<String> = sides.iter().map(|side| name_of(side)).collect();
    names.join(" - ")
}

impl Workbench {
    pub(super) fn focus_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let left = self.compare.fields[LEFT].clone();
        left.update(cx, |input, cx| input.focus(window, cx));
    }

    /// The sides the fields name, the empty ones left out; the reason when one
    /// of them is not there.
    fn typed_sides(&self, cx: &App) -> Result<Vec<Given>, String> {
        let count = if self.compare.three { 3 } else { 2 };
        let mut sides = Vec::new();
        for (field, loose) in self
            .compare
            .fields
            .iter()
            .zip(&self.compare.loose)
            .take(count)
        {
            let value = field.read(cx).value().to_string();
            match loose {
                Some((loose, name)) if *name == value => sides.push(self.given(*loose, name, cx)?),
                _ => {
                    let path = value.trim().trim_matches('"');
                    if !path.is_empty() {
                        sides.push(Given::Path(PathBuf::from(path)));
                    }
                }
            }
        }
        Ok(sides)
    }

    fn given(&self, loose: Loose, name: &str, cx: &App) -> Result<Given, String> {
        match loose {
            Loose::Clipboard => {
                of_clipboard(cx).ok_or_else(|| "There is no text on the clipboard".to_string())
            }
            Loose::Tab(id) => self
                .given_of_tab(id, cx)
                .ok_or_else(|| format!("{name} is not open any more")),
        }
    }

    /// A tab as a side: its file, or a copy of its text when it has none.
    pub(super) fn given_of_tab(&self, id: u64, cx: &App) -> Option<Given> {
        let tab = self.tab(id)?;
        if let Some(path) = tab.path() {
            return Some(Given::Path(path.to_path_buf()));
        }
        match &tab.content {
            super::tabs::Content::Text(text) => Some(Given::Text {
                name: tab.title(),
                text: text.text(cx),
            }),
            _ => None,
        }
    }

    pub(super) fn compare_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.typed_sides(cx) {
            Ok(sides) if sides.len() < 2 => {
                self.notify("Name the left side and the right one", None, cx);
            }
            Ok(sides) => self.compare_given(sides, window, cx),
            Err(why) => self.notify(why, None, cx),
        }
    }

    /// The clipboard on the left and a tab on the right.
    pub(super) fn compare_with_clipboard(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.given_of_tab(id, cx) else {
            return;
        };
        match self.given(Loose::Clipboard, CLIPBOARD, cx) {
            Ok(clipboard) => self.compare_given(vec![clipboard, tab], window, cx),
            Err(why) => self.notify(why, None, cx),
        }
    }

    pub(super) fn compare_with_chosen(
        &mut self,
        other: Given,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(chosen) = Self::chosen_for_comparing(cx) {
            self.compare_given(vec![chosen, other], window, cx);
        }
    }

    /// Compare sides that may be texts without a file.
    pub(super) fn compare_given(
        &mut self,
        sides: Vec<Given>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = sides.iter().filter_map(Given::path).cloned().collect();
        if paths.len() == sides.len() {
            self.start_compare(paths, window, cx);
        } else if sides.len() != 2 {
            self.notify("A text without a file has one other side", None, cx);
        } else if let Some(other) = paths.iter().find(|path| !path.is_file()) {
            let said = if other.is_dir() {
                "A text is compared with a file, not with a folder".to_string()
            } else {
                format!("{} is not there", other.display())
            };
            self.notify(said, None, cx);
        } else {
            self.compare_two(sides, false, window, cx);
        }
    }

    /// Compare files or folders, from wherever the sides come.
    pub(super) fn start_compare(
        &mut self,
        mut sides: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !(2..=3).contains(&sides.len()) {
            self.notify("Compare takes two or three files or folders", None, cx);
            self.let_waiting_go();
            return;
        }
        if let Some(gone) = sides.iter().find(|side| !side.exists()) {
            self.notify(format!("{} is not there", gone.display()), None, cx);
            self.let_waiting_go();
            return;
        }
        // A file and a folder: the file of the same name in the folder.
        let file = sides.iter().find(|side| side.is_file()).cloned();
        if let Some(file) = file.filter(|_| sides.iter().any(|side| side.is_dir())) {
            for side in &mut sides {
                if side.is_dir() {
                    let there = side.join(name_of(&file));
                    if !there.is_file() {
                        let said = format!("{} has no {}", name_of(side), name_of(&file));
                        self.notify(said, None, cx);
                        self.let_waiting_go();
                        return;
                    }
                    *side = there;
                }
            }
        }
        self.remember_comparison(&sides, window, cx);
        if sides.iter().all(|side| side.is_dir()) {
            self.compare_folders(sides, window, cx);
        } else {
            self.compare_files(sides, false, window, cx);
        }
    }

    fn remember_comparison(
        &mut self,
        sides: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        config::update(cx, |settings| {
            let recent = &mut settings.compare_recent;
            recent.retain(|known| known.as_slice() != sides);
            recent.insert(0, sides.to_vec());
            recent.truncate(RECENT);
        });
        self.compare.three = sides.len() > BASE;
        for (index, side) in sides.iter().enumerate() {
            let text = side.display().to_string();
            let input = self.compare.fields[index].clone();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    /// Files or folders dropped on the section fill the fields from the left;
    /// two or three are compared at once.
    fn drop_on_compare(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match paths.len() {
            0 => {}
            1 => self.fill_side(LEFT, &paths[0], window, cx),
            _ => self.start_compare(paths.into_iter().take(3).collect(), window, cx),
        }
    }

    fn fill_side(
        &mut self,
        side: usize,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = path.display().to_string();
        let input = self.compare.fields[side].clone();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }

    fn choose_side(
        &mut self,
        side: usize,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = if folder { Asked::Folder } else { Asked::File };
        let asking = ask(what, None, "", window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.fill_side(side, &path, window, cx)
                });
            }
        })
        .detach();
    }

    fn swap_sides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [left, right, _] = self.compare.fields.clone();
        let (a, b) = (
            left.read(cx).value().to_string(),
            right.read(cx).value().to_string(),
        );
        left.update(cx, |input, cx| input.set_value(b, window, cx));
        right.update(cx, |input, cx| input.set_value(a, window, cx));
        self.compare.loose.swap(LEFT, RIGHT);
    }

    /// What a side can be besides a path: the clipboard, and the tabs that
    /// have no file.
    fn loose_menu(
        &mut self,
        side: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let act = |loose: Loose| Box::new(Do(Act::FillSide(side, loose)));
        let mut menu = NativeMenu::new().menu(CLIPBOARD, act(Loose::Clipboard));
        let untitled: Vec<(u64, String)> = self
            .tabs()
            .filter(|tab| tab.path().is_none())
            .filter(|tab| matches!(tab.content, super::tabs::Content::Text(_)))
            .map(|tab| (tab.id, tab.title()))
            .collect();
        if !untitled.is_empty() {
            menu = menu.separator();
        }
        for (id, title) in untitled {
            menu = menu.menu(title, act(Loose::Tab(id)));
        }
        menu.show(at, window, cx);
    }

    pub(super) fn fill_loose(
        &mut self,
        side: usize,
        loose: Loose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match loose {
            Loose::Clipboard => CLIPBOARD.to_string(),
            Loose::Tab(id) => match self.tab(id) {
                Some(tab) => tab.title(),
                None => return,
            },
        };
        self.fill_side(side, std::path::Path::new(&name), window, cx);
        self.compare.loose[side] = Some((loose, name));
    }

    /// What another launch asks for (spec 18.6).
    pub(super) fn receive_compare(
        &mut self,
        mut paths: Vec<PathBuf>,
        how: Comparing,
        wait: Option<Rc<Waiter>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only `--diff` and `--merge` can wait.
        let can_wait = matches!(how, Comparing::Now | Comparing::Merge);
        self.next_done = wait.filter(|_| can_wait).into_iter().collect();
        match how {
            Comparing::Now => self.start_compare(paths, window, cx),
            Comparing::Merge if paths.len() == 4 => {
                let result = paths.pop();
                self.merge_three(paths, result, window, cx);
            }
            Comparing::Merge => {
                self.notify(
                    "--merge takes the left, the right, the base and the result",
                    None,
                    cx,
                );
                self.let_waiting_go();
            }
            Comparing::Gather => self.gather(paths, window, cx),
            Comparing::Choose => {
                if let Some(path) = paths.pop() {
                    self.choose_for_comparing(Given::Path(path), cx);
                }
            }
            Comparing::WithChosen => match (Self::chosen_for_comparing(cx), paths.pop()) {
                (Some(chosen), Some(path)) => {
                    self.compare_given(vec![chosen, Given::Path(path)], window, cx);
                }
                _ => self.notify("Choose a file or a folder for comparing first", None, cx),
            },
        }
    }

    /// The launch that waits for a comparison that never came goes.
    pub(super) fn let_waiting_go(&mut self) {
        self.next_done.clear();
    }

    /// The launch that waits for the comparison that comes next waits for
    /// this tab.
    pub(super) fn wait_on(&mut self, id: u64) {
        if !self.next_done.is_empty() {
            let waiters = std::mem::take(&mut self.next_done);
            self.waiters.entry(id).or_default().extend(waiters);
        }
    }

    /// Paths from Explorer, a few at a time: once nothing more comes, one is
    /// chosen for comparing and two or three are compared.
    fn gather(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let gathered = cx.default_global::<Gathered>();
        gathered.paths.extend(paths);
        gathered.launches += 1;
        let launch = gathered.launches;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TOGETHER).await;
            let _ = this.update_in(cx, |this, window, cx| this.gathered(launch, window, cx));
        })
        .detach();
    }

    fn gathered(&mut self, launch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let gathered = cx.default_global::<Gathered>();
        if gathered.launches != launch {
            return;
        }
        let mut paths = std::mem::take(gathered).paths;
        paths.dedup();
        match paths.len() {
            0 => {}
            1 => self.choose_for_comparing(Given::Path(paths.remove(0)), cx),
            2 | 3 => self.start_compare(paths, window, cx),
            _ => self.notify("Choose two or three files or folders to compare", None, cx),
        }
    }

    /// The first side of a comparison, chosen in the tree or in a tab.
    pub(super) fn choose_for_comparing(&mut self, side: Given, cx: &mut Context<Self>) {
        let said = format!("{} is chosen for comparing", side.name());
        self.notify(said, None, cx);
        cx.set_global(ChosenForComparing(side));
    }

    pub(super) fn chosen_for_comparing(cx: &App) -> Option<Given> {
        cx.try_global::<ChosenForComparing>()
            .map(|chosen| chosen.0.clone())
            .filter(|side| side.path().is_none_or(|path| path.exists()))
    }

    pub(super) fn compare_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let three = self.compare.three;
        let head = self.sidebar_head("Compare".into(), cx).child(
            icon_button(
                "compare.three",
                if three { "minus" } else { "plus" },
                if three { "Two sides" } else { "Three sides" },
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.compare.three = !this.compare.three;
                cx.notify();
            })),
        );
        let sides: &[usize] = if three {
            &[LEFT, BASE, RIGHT]
        } else {
            &[LEFT, RIGHT]
        };
        let fields = sides.iter().map(|side| {
            let side = *side;
            let label = match side {
                LEFT => "Left",
                RIGHT => "Right",
                _ => "Base",
            };
            div()
                .id(SharedString::from(format!("compare.side.{side}")))
                .flex()
                .flex_col()
                .gap(u(4.))
                .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.chosen()))
                .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    if let Some(path) = paths.paths().first() {
                        this.fill_side(side, path, window, cx);
                    }
                }))
                .child(
                    div()
                        .text_size(u(11.))
                        .text_color(hsla(p.muted))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(2.))
                        .child(div().flex_1().min_w_0().child(field(
                            &self.compare.fields[side],
                            false,
                            window,
                            cx,
                        )))
                        .child(
                            icon_button(
                                format!("compare.file.{side}"),
                                "open-file",
                                "Choose a file",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.choose_side(side, false, window, cx);
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                format!("compare.folder.{side}"),
                                "folder",
                                "Choose a folder",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.choose_side(side, true, window, cx);
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                format!("compare.loose.{side}"),
                                "more",
                                "The clipboard or a tab without a file",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, event: &ClickEvent, window, cx| {
                                    this.loose_menu(side, event.position(), window, cx);
                                },
                            )),
                        ),
                )
        });
        // The id keeps `Compare` apart from the button of a file changed on
        // the disk, which may be in sight at the same time.
        let buttons = div()
            .id("compare.buttons")
            .flex()
            .gap(u(6.))
            .child(
                main_button("Compare", false, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.compare_typed(window, cx))),
            )
            .child(
                button("Swap", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.swap_sides(window, cx))),
            );
        let recent = config::settings(cx).compare_recent.clone();
        let nothing_yet = recent.is_empty();
        let rows = recent.into_iter().enumerate().map(|(index, sides)| {
            let paths: Vec<String> = sides
                .iter()
                .map(|side| side.display().to_string())
                .collect();
            let again = sides.clone();
            div()
                .id(("recent", index))
                .debug_selector(move || format!("compare.recent.{index}"))
                .h(u(25.))
                .px(u(14.))
                .flex()
                .items_center()
                .gap(u(6.))
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover()))
                .tooltip(super::controls::hint(paths.join("\n")))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_compare(again.clone(), window, cx);
                }))
                .child(div().flex_1().min_w_0().truncate().child(names_of(&sides)))
                .child(
                    icon_button(format!("compare.forget.{index}"), "close", "Forget it", cx)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            config::update(cx, |settings| {
                                if index < settings.compare_recent.len() {
                                    settings.compare_recent.remove(index);
                                }
                            });
                        })),
                )
        });
        let section = div()
            .id("compare-section")
            .size_full()
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.chosen()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_on_compare(paths.paths().to_vec(), window, cx);
            }))
            .child(head)
            .child(
                div()
                    .p(u(12.))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .children(fields)
                    .child(buttons),
            )
            .child(
                div()
                    .px(u(14.))
                    .pt(u(10.))
                    .pb(u(4.))
                    .text_size(u(11.))
                    .text_color(hsla(p.muted))
                    .child("Recent"),
            )
            .children(rows)
            .when(nothing_yet, |section| {
                section.child(
                    div()
                        .debug_selector(|| "compare.nothing-yet".into())
                        .px(u(14.))
                        .text_color(hsla(p.muted))
                        .child("The comparisons you make are listed here."),
                )
            });
        div().size_full().child(section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob of GPUI brings a `test` of its own along.
    use std::prelude::v1::test;

    #[test]
    fn a_comparison_is_named_by_its_folders() {
        let sides = [PathBuf::from("work/harbor"), PathBuf::from("work/fork")];
        assert_eq!(names_of(&sides), "harbor - fork");
        assert_eq!(RIGHT, 1);
    }
}
