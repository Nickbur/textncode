//! npm scripts and the terminal they run in (spec 9.6): the list in the
//! sidebar and the buttons beside the scripts of an open `package.json`.

use super::act::Act;
use super::command::Do;
use super::controls::{button, drawing, field, file_icon, hint, icon_button, lit, match_style};
use super::files_view::{SEARCH_HERE, TERMINAL_HERE};
use super::notices::Offered;
use super::tabs::Target;
use super::tabs::reveal_label;
use super::text_tab::TextTab;
use super::theme::{POPOVER, hsla, palette, tabular_numbers, u};
use super::{Workbench, config};
use crate::files::{disk, name_of};
use crate::npm::{self, Script};
use crate::terminal::{self, Choice};
use crate::text::encoding::Charset;
use crate::text::fuzzy;
use gpui_kit::component::input::{EditorState, InputEvent, InputState, RopeExt as _};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// With more packages than this the list opens closed.
const FEW: usize = 3;
/// The width of the margin with the buttons of a `package.json`.
pub(super) const MARGIN: f32 = 26.;

/// A `package.json` that has scripts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Package {
    pub path: PathBuf,
    /// Its folder as the project names it.
    pub name: String,
    pub scripts: Vec<Script>,
}

impl Package {
    fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(&self.path)
    }
}

pub(crate) struct ScriptsView {
    pub filter: Entity<InputState>,
    /// Those that are not the way they were at first.
    turned: HashSet<PathBuf>,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Package(usize, bool),
    Script(usize, usize, Vec<usize>),
}

impl ScriptsView {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> ScriptsView {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let typed = cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        ScriptsView {
            filter,
            turned: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        }
    }

    /// The rows for what is typed in the filter. Typing opens what has a fit.
    fn rows(&self, packages: &[Package], query: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        for (index, package) in packages.iter().enumerate() {
            let open = (packages.len() <= FEW) != self.turned.contains(&package.path);
            let typed = !query.is_empty();
            let own = typed && fuzzy::fit(query, &package.name).is_some();
            let scripts: Vec<Row> = package
                .scripts
                .iter()
                .enumerate()
                .filter_map(|(number, script)| {
                    let fit = fuzzy::fit(query, &script.name);
                    let at = fit.map(|fit| fit.at);
                    (own || at.is_some())
                        .then(|| Row::Script(index, number, at.unwrap_or_default()))
                })
                .collect();
            if typed && scripts.is_empty() {
                continue;
            }
            rows.push(Row::Package(index, open || typed));
            if open || typed {
                rows.extend(scripts);
            }
        }
        rows
    }
}

/// Read the packages among the files of a project.
fn packages(folder: &Path, files: &[String]) -> Vec<Package> {
    files
        .iter()
        .filter(|name| name.rsplit('/').next() == Some("package.json"))
        .filter_map(|name| {
            let path = super::project::under(folder, name);
            let loaded = disk::read(&path, None, Charset::UTF8, true).ok()?;
            let scripts = npm::scripts(&loaded.decoded.text);
            let name = match name.rsplit_once('/') {
                Some((folder, _)) => folder.to_string(),
                None => name_of(folder),
            };
            (!scripts.is_empty()).then_some(Package {
                path,
                name,
                scripts,
            })
        })
        .collect()
}

impl Workbench {
    pub(super) fn packages(&self) -> &[Package] {
        self.project
            .as_ref()
            .map_or(&[], |project| &project.packages)
    }

    /// Read the scripts of the project again.
    pub(super) fn read_packages(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let (folder, files) = (project.folder.clone(), project.files.clone());
        let reading = cx.background_spawn({
            let folder = folder.clone();
            async move { packages(&folder, &files) }
        });
        cx.spawn(async move |this, cx| {
            let found = reading.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(project) = this.project.as_mut().filter(|p| p.folder == folder)
                    && project.packages != found
                {
                    project.packages = found;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn run_script(&mut self, folder: &Path, name: &str, cx: &mut Context<Self>) {
        match npm::command(name) {
            Some(command) => self.open_terminal(folder, Some(&command), cx),
            None => {
                let text = format!("{name} has characters a command line can't carry");
                self.notify(text, None, cx);
            }
        }
    }

    /// Open the terminal in a folder, and say so if there is none.
    pub(super) fn open_terminal(
        &mut self,
        folder: &Path,
        command: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        // Tests start no programs.
        #[cfg(test)]
        let started = {
            let told = command.unwrap_or_default().to_string();
            self.started.push((folder.to_path_buf(), told));
            anyhow::Ok(())
        };
        #[cfg(not(test))]
        let started = run_in_terminal(folder, command, cx);
        if let Err(error) = started {
            log::warn!("no terminal: {}", error.root_cause());
            self.notify(error.to_string(), Some(Offered::Terminal), cx);
        }
    }

    // The section of the sidebar

    pub(super) fn scripts_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let query = self.scripts.filter.read(cx).value().trim().to_string();
        let rows = self.scripts.rows(self.packages(), &query);
        let count = rows.len();
        let empty = match (self.packages().is_empty(), count) {
            (true, _) => Some("No package.json with scripts in this folder"),
            (false, 0) => Some("No script has this name"),
            _ => None,
        };
        let list = uniform_list(
            "scripts",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                rows.get(range)
                    .unwrap_or_default()
                    .iter()
                    .map(|row| this.scripts_row(row, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scripts.scroll)
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sidebar_head("npm scripts".into(), cx))
            .child(
                div()
                    .p(u(12.))
                    .flex_none()
                    .border_b_1()
                    .border_color(hsla(p.line))
                    .child(field(&self.scripts.filter, false, window, cx)),
            )
            .children(empty.map(|text| {
                div()
                    .p(u(14.))
                    .text_color(hsla(p.muted))
                    .debug_selector(|| "scripts.empty".into())
                    .child(text)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(list)
                    .vertical_scrollbar(&self.scripts.scroll),
            )
    }

    fn scripts_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let line = |id: String| {
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .h(u(26.))
                .w_full()
                .pr(u(12.))
                .flex()
                .items_center()
                .gap(u(6.))
                .cursor_pointer()
                .hover(move |style| style.bg(p.hover()))
        };
        match row {
            Row::Package(index, open) => {
                let Some(package) = self.packages().get(*index) else {
                    return div().into_any_element();
                };
                let (path, menu_path) = (package.path.clone(), package.path.clone());
                let arrow = if *open {
                    "chevron-down"
                } else {
                    "chevron-right"
                };
                line(format!("package.{}", package.name))
                    .pl(u(8.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.scripts.turned.remove(&path) {
                            this.scripts.turned.insert(path.clone());
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        move |event: &MouseDownEvent, window, cx| {
                            package_menu(&menu_path).show(event.position, window, cx);
                        },
                    )
                    .child(drawing(arrow, 14., hsla(p.muted)))
                    .child(file_icon("package.json", cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(package.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(u(11.))
                            .text_color(hsla(p.muted))
                            .font_features(tabular_numbers())
                            .child(package.scripts.len().to_string()),
                    )
                    .into_any_element()
            }
            Row::Script(index, number, at) => {
                let package = self.packages().get(*index);
                let found =
                    package.and_then(|package| Some((package, package.scripts.get(*number)?)));
                let Some((package, script)) = found else {
                    return div().into_any_element();
                };
                let run = Act::RunScript(package.folder().to_path_buf(), script.name.clone());
                let (path, at_line) = (package.path.clone(), script.line);
                let runs = super::palette::runs(&script.name, at);
                line(format!("script.{}.{}", package.name, script.name))
                    .pl(u(24.))
                    .tooltip(hint(script.runs.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let target = Target {
                            line: at_line,
                            columns: 0..0,
                        };
                        this.open_at(&path, true, Some(target), window, cx);
                    }))
                    .child(run_button(
                        format!("run.{}.{}", package.name, script.name),
                        &script.name,
                        run,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_none()
                            .child(lit(&script.name, &runs, match_style(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(u(11.))
                            .text_color(hsla(p.muted))
                            .child(script.runs.clone()),
                    )
                    .into_any_element()
            }
        }
    }

    // The buttons beside the text

    /// The buttons beside the scripts of a `package.json`, and the places over
    /// their names that offer the same.
    pub(super) fn script_marks(&self, tab: &TextTab, cx: &App) -> Option<ScriptMarks> {
        let path = tab.path.as_deref().filter(|path| is_package(path))?;
        let scripts = npm::scripts(&tab.text(cx));
        (!scripts.is_empty()).then(|| ScriptMarks {
            editor: tab.editor.clone(),
            folder: path.parent().unwrap_or(path).to_path_buf(),
            scripts,
        })
    }
}

pub(super) fn is_package(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "package.json")
}

fn package_menu(path: &Path) -> NativeMenu {
    let folder = path.parent().unwrap_or(path).to_path_buf();
    let act = |act: Act| Box::new(Do(act));
    NativeMenu::new()
        .menu("Open package.json", act(Act::Open(path.to_path_buf())))
        .menu(SEARCH_HERE, act(Act::SearchIn(vec![folder.clone()])))
        .menu(TERMINAL_HERE, act(Act::Terminal(folder)))
        .separator()
        .menu("Show in the tree", act(Act::ShowInTree(path.to_path_buf())))
        .menu(reveal_label(), act(Act::Reveal(path.to_path_buf())))
}

fn run_button(id: String, name: &str, run: Act, cx: &App) -> Stateful<Div> {
    icon_button(id, "play", format!("Run {name}"), cx)
        .size(u(20.))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(Box::new(Do(run.clone())), cx);
        })
}

/// Drawn over an editor with a `package.json`. It has to be a child after the
/// editor: only then it knows where the rows of this frame are.
#[derive(IntoElement)]
pub(super) struct ScriptMarks {
    editor: Entity<EditorState>,
    folder: PathBuf,
    scripts: Vec<Script>,
}

impl RenderOnce for ScriptMarks {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        canvas(
            move |bounds, window, cx| self.place(bounds, window, cx),
            |_, marks: Vec<AnyElement>, window, cx| {
                for mut mark in marks {
                    mark.paint(window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl ScriptMarks {
    fn place(&self, layer: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let state = self.editor.read(cx);
        let Some(height) = state.line_height() else {
            return Vec::new();
        };
        let text = state.text();
        let places: Vec<_> = self
            .scripts
            .iter()
            .filter(|script| script.line < text.lines_len())
            .filter_map(|script| {
                let row = state.row_bounds(script.line)?;
                let shown = row.top() >= layer.top() - height && row.top() < layer.bottom();
                let name = state.range_to_bounds(&script.at);
                shown.then_some((script, row, name))
            })
            .collect();
        let mut marks = Vec::new();
        for (script, row, name) in places {
            let run = Act::RunScript(self.folder.clone(), script.name.clone());
            let size = size(u(MARGIN).to_pixels(window.rem_size()), height);
            let mark = div()
                .w(size.width)
                .h(size.height)
                .flex()
                .items_center()
                .justify_center()
                .child(run_button(
                    format!("margin.{}", script.name),
                    &script.name,
                    run.clone(),
                    cx,
                ));
            marks.push((
                mark.into_any_element(),
                point(layer.left(), row.top()),
                size,
            ));
            if let Some(name) = name {
                let mark = name_place(&script.name, name.size, run);
                marks.push((mark.into_any_element(), name.origin, name.size));
            }
        }
        marks
            .into_iter()
            .map(|(mut mark, at, size)| {
                mark.prepaint_as_root(at, size.into(), window, cx);
                mark
            })
            .collect()
    }
}

/// An invisible place over the name of a script; the pointer over it brings up
/// the button.
fn name_place(name: &str, size: Size<Pixels>, run: Act) -> Stateful<Div> {
    let selector = format!("script-name.{name}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .w(size.width)
        .h(size.height)
        .hoverable_tooltip(move |_, cx| {
            let run = run.clone();
            cx.new(|_| RunCard(run)).into()
        })
}

struct RunCard(Act);

impl Render for RunCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let run = self.0.clone();
        div().p(u(4.)).child(
            div()
                .p(u(6.))
                .rounded(POPOVER)
                .border_1()
                .border_color(hsla(p.input))
                .bg(hsla(p.panel))
                .shadow_lg()
                .font_family(".SystemUIFont")
                .text_size(u(12.))
                .text_color(hsla(p.text))
                .child(button("Run script", cx).on_click(move |_, window, cx| {
                    window.dispatch_action(Box::new(Do(run.clone())), cx);
                })),
        )
    }
}

/// Open the terminal of the settings in a folder, and run something there.
pub(super) fn run_in_terminal(
    folder: &Path,
    command: Option<&str>,
    cx: &App,
) -> anyhow::Result<()> {
    let settings = config::settings(cx);
    let choice = Choice {
        name: &settings.terminal,
        program: &settings.terminal_program,
        arguments: &settings.terminal_arguments,
    };
    let launch = terminal::launch(choice, folder, command)?;
    terminal::start(&launch, folder)
}
