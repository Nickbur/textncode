//! The window (spec 2): a rail of sections, the sidebar, tabs in one or two
//! groups, the status bar. [`Workbench`] holds everything a window shows; the
//! other files draw its parts and run its commands.

mod act;
mod author;
mod between;
mod blame;
mod branches;
mod carry;
mod change_rows;
mod changes;
pub mod command;
mod commit;
mod compare_view;
pub mod config;
mod controls;
mod definitions;
mod dialogs;
mod diff_map;
mod diff_sides;
mod diff_tab;
mod earlier;
mod editing;
mod files;
mod files_view;
mod find_bar;
mod folders;
mod frame;
mod git_menu;
mod history;
mod history_filter;
mod huge_editor;
mod huge_find;
mod huge_tab;
mod huge_view;
mod list_keys;
mod menus;
mod merge;
mod minimap;
mod motion;
mod moves;
mod note_marks;
mod note_places;
mod notes;
mod notes_list;
mod notices;
mod open_files;
mod overlay;
mod paint;
mod pair;
mod palette;
mod pasting;
mod path_line;
mod picture_tab;
mod pictures;
mod preview;
mod project;
mod rebase;
pub mod receiving;
mod replacing;
mod restore;
mod reviewing;
mod run;
mod scripts;
mod search_view;
mod settings_window;
mod shell;
#[cfg(debug_assertions)]
mod staging;
mod status_bar;
mod styled;
mod symbols;
mod tabs;
mod text_tab;
pub mod theme;
mod title;
mod title_bar;
mod trail;
mod tree_keys;
pub mod updates;
mod versions;
mod watch;
mod welcome;
#[cfg(test)]
mod window_tests;
pub mod word_menu;
mod working;

use crate::instance::{Waiter, Wish};
use crate::keeping::Keeper;
use crate::session::{Session, Store};
use crate::settings::CommitPanel;
use crate::window_frame::{Frame, Opening};
use command::{Do, Run};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use theme::{hsla, palette, u};

pub use motion::follow_system as follow_system_motion;

pub const MIN_SIDEBAR: f32 = 200.;
pub const MAX_SIDEBAR: f32 = 480.;

/// How long the window waits after a change before the session is written and
/// the marks are counted again (spec 3.6).
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Files,
    Search,
    Changes,
    Compare,
    Scripts,
    Notes,
}

impl Section {
    const ALL: [Section; 6] = [
        Section::Files,
        Section::Search,
        Section::Changes,
        Section::Scripts,
        Section::Compare,
        Section::Notes,
    ];
}

/// What the pressed mouse button is moving.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Sidebar,
    Split,
    /// The edge between the commits and the details of one, by the number of
    /// the tab.
    Details(u64),
    /// The edge between the message of a commit and its files.
    About(u64),
    /// The edge between the versions of a file and their comparison.
    Versions,
    Minimap,
    /// The map of a comparison, by the number of its tab.
    DiffMap(u64),
}

pub(crate) struct Workbench {
    focus: FocusHandle,
    window: AnyWindowHandle,
    /// The block of columns the keyboard draws.
    columns: Option<crate::text::columns::Block>,
    /// Keeps the open tabs; a window of a test has none.
    keeper: Option<Keeper>,
    frame: Option<Frame>,
    pub(crate) project: Option<project::Project>,
    /// Why there is nothing about git in the window.
    git_unfit: Option<crate::git::Unfit>,

    pub(crate) section: Section,
    pub(crate) sidebar: bool,
    sidebar_width: f32,
    /// The user has put the status bar away.
    status_hidden: bool,
    /// The sizes of the details of a commit while one of their edges is
    /// dragged.
    held_panel: Option<CommitPanel>,
    tree: files_view::TreeView,
    pub(crate) search: search_view::SearchView,
    changes: changes::ChangesView,
    /// The changed files one goes through, until something about them changes.
    review_order: std::cell::OnceCell<Vec<reviewing::Stop>>,
    stood: reviewing::Stood,
    /// The file that is compared with a branch once that is chosen.
    asked_file: Option<(PathBuf, String)>,
    pub(crate) scripts: scripts::ScriptsView,
    pub(crate) compare: compare_view::CompareView,
    pub(crate) notes: notes::NotesView,
    /// The colours the open comparisons were painted with, and what they leave
    /// out.
    look: theme::Look,
    overlook: crate::text::sameness::Overlooked,

    pub(crate) groups: Vec<tabs::Group>,
    /// Folders of committed files that were closed, and files that were opened
    /// to show what hides under them, by their names.
    turned_commits: std::collections::HashSet<String>,
    pub(crate) group: usize,
    /// The second group stands below the first.
    stacked: bool,
    ratio: f32,
    main: Bounds<Pixels>,
    tab_ids: u64,
    untitled: usize,
    closed: Vec<PathBuf>,
    /// Tabs to close once they are saved, and what goes with them.
    closing: Option<(Vec<u64>, dialogs::Leave)>,

    pub(crate) find: find_bar::FindBar,
    /// The places of the caret, back and forward.
    trail: trail::Trail,
    pub(crate) word_menu: Option<word_menu::WordMenu>,
    /// The editor that was typed into last, and how long its text was then.
    typed_into: Option<(EntityId, usize)>,
    pub(crate) palette: Option<palette::PaletteView>,
    pub(crate) dialog: Option<dialogs::Dialog>,
    dialog_focus: FocusHandle,
    /// The word some dialogs want typed.
    typed_word: Entity<InputState>,
    pub(crate) notices: Vec<notices::Notice>,
    notice_ids: u64,
    /// A git command that takes a while: "Fetching".
    pub(crate) working: Option<working::Working>,
    /// The repositories git talks to a server for.
    remote_work: working::Waits,
    /// The lists of the Git section have the keys.
    repositories_keys: FocusHandle,
    changes_keys: FocusHandle,
    /// The tabs opened just now, which grow into their place.
    tab_fresh: motion::FreshRows,
    /// How wide each tab was drawn, for the place it leaves when it closes.
    tab_widths: Rc<std::cell::RefCell<std::collections::HashMap<u64, Pixels>>>,
    /// Names the motions of the window: a closed tab, the sidebar.
    motions: u64,
    /// Whether the sidebar was shown when the window was drawn last, and how
    /// it changed just now: shown, or hidden while it still shrinks.
    sidebar_drawn: Option<bool>,
    sidebar_turn: Option<(bool, u64)>,
    /// The repositories whose status is read again.
    reading: working::Waits,
    /// A save of the session that waits for the typing to pause.
    settling: bool,
    last_fetch: std::time::Instant,
    watch: Option<watch::Watch>,
    drag: Option<Drag>,
    /// The launches that wait for the comparison that comes next (spec 18.6).
    next_done: Vec<Rc<Waiter>>,
    /// The same for the tabs that are open, by their number: two launches may
    /// wait for one tab, and one launch for several.
    waiters: std::collections::HashMap<u64, Vec<Rc<Waiter>>>,
    /// The terminals a test would have seen, with what runs in them.
    #[cfg(test)]
    started: Vec<(PathBuf, String)>,
    _subscriptions: Vec<Subscription>,
}

impl Workbench {
    pub(crate) fn new(store: Option<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |this, _, cx| {
            let settings = config::settings(cx).clone();
            theme::apply(cx, &settings);
            this.repaint_diffs(cx);
            cx.notify();
        });
        let settings = cx.observe_in(&config::shared(cx), window, |this, _, window, cx| {
            this.settings_changed(window, cx);
        });
        // A field or a view that had the keys is gone: the open file gets them.
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            if this.dialog.is_none() && this.palette.is_none() {
                this.focus_active(window, cx);
            }
        });
        let moved = cx.observe_window_bounds(window, Self::window_moved);
        let monitor = cx.observe_window_display(window, Self::window_moved);
        let used = cx.observe_window_activation(window, |this, window, cx| {
            this.came_to_front(window, cx);
        });
        let gone = cx.on_release(|_, cx| cx.defer(Self::tell_shown_folders));
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            view.update(cx, |this, cx| this.may_close(cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = search_view::SearchView::new(window, cx);
        let changes = changes::ChangesView::new();
        let scripts = scripts::ScriptsView::new(window, cx);
        let compare = compare_view::CompareView::new(window, cx);
        let find = find_bar::FindBar::new(window, cx);
        let sidebar_width = config::settings(cx).sidebar_width;
        let mut this = Workbench {
            focus,
            window: window.window_handle(),
            columns: None,
            keeper: store.map(Keeper::new),
            // A window nobody moves comes back as well.
            frame: Frame::of(window, cx),
            project: None,
            git_unfit: crate::git::unfit(),
            section: Section::default(),
            sidebar: true,
            sidebar_width,
            status_hidden: false,
            held_panel: None,
            tree: files_view::TreeView::new(cx),
            search,
            changes,
            review_order: std::cell::OnceCell::new(),
            stood: reviewing::Stood::default(),
            asked_file: None,
            scripts,
            compare,
            notes: notes::NotesView::default(),
            look: theme::look(),
            overlook: config::settings(cx).overlook,
            groups: vec![tabs::Group::default()],
            turned_commits: std::collections::HashSet::new(),
            group: 0,
            stacked: false,
            ratio: 0.5,
            main: Bounds::default(),
            tab_ids: 0,
            untitled: 0,
            closed: Vec::new(),
            closing: None,
            find,
            trail: trail::Trail::default(),
            word_menu: None,
            typed_into: None,
            palette: None,
            dialog: None,
            dialog_focus: cx.focus_handle(),
            typed_word: cx.new(|cx| InputState::new(window, cx)),
            notices: Vec::new(),
            notice_ids: 0,
            working: None,
            remote_work: working::Waits::default(),
            repositories_keys: cx.focus_handle(),
            changes_keys: cx.focus_handle(),
            tab_fresh: motion::FreshRows::default(),
            tab_widths: Rc::default(),
            motions: 0,
            sidebar_drawn: None,
            sidebar_turn: None,
            reading: working::Waits::default(),
            settling: false,
            last_fetch: std::time::Instant::now(),
            watch: None,
            drag: None,
            next_done: Vec::new(),
            waiters: std::collections::HashMap::new(),
            #[cfg(test)]
            started: Vec::new(),
            _subscriptions: vec![appearance, settings, lost, moved, monitor, used, gone],
        };
        this.tell_repairs(cx);
        Self::listen_to_notes(cx);
        this.keep_watching(window, cx);
        this
    }

    /// The first thing a window shows: what it had, what the program was
    /// started with, or an empty tab.
    /// Bring back the tabs, then open what the launch named: files and
    /// folders, or a comparison.
    pub(crate) fn begin(
        &mut self,
        files: Vec<PathBuf>,
        wish: Option<Wish>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restore(window, cx);
        // A file is read beside the window and gets its tab a little later.
        let comes = wish.is_some() || files.iter().any(|path| !path.is_dir());
        self.open_paths(files, window, cx);
        if let Some(Wish::Compare { paths, how, wait }) = wish {
            self.receive_compare(paths, how, wait.map(Waiter::new), window, cx);
        }
        if !comes && self.tabs().next().is_none() && config::settings(cx).start_empty {
            self.new_file(window, cx);
        }
    }

    /// Settings that were out of range or that nobody knows are told once, in
    /// the first window.
    fn tell_repairs(&mut self, cx: &mut Context<Self>) {
        let shared = config::shared(cx);
        let repairs = shared.update(cx, |config, _| std::mem::take(&mut config.repairs));
        if !repairs.standard.is_empty() {
            let names = repairs.standard.join(", ");
            self.notify(format!("Set back to standard: {names}"), None, cx);
        }
        if !repairs.unknown.is_empty() {
            let names = repairs.unknown.join(", ");
            let said =
                format!("This version doesn't know some settings and has left them out: {names}");
            self.notify(said, None, cx);
        }
    }

    /// Work that needs the window, from a place that has none at hand. It may be
    /// in the middle of drawing or of another event, so it comes after that.
    fn in_window(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (window, view) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = view.update(cx, |this, cx| work(this, window, cx));
            });
        });
    }

    /// The window has another place, size, state or monitor.
    fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame = Frame::of(window, cx).or(self.frame);
        frame::used(self.frame, cx);
        self.settle(window, cx);
    }

    /// Wait for the typing to pause, then write the session and count the
    /// marks of the changed file.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settling {
            return;
        }
        self.settling = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.settling = false;
                this.refresh_marks(window, cx);
                this.refresh_diffs(window, cx);
                this.refresh_previews(cx);
                this.refresh_symbols(cx);
                this.refresh_words(cx);
                this.keep_session(cx);
                this.keep_drafts(cx);
                frame::write(cx);
            });
        })
        .detach();
    }
}

/// Open a window with a folder of its own, files, or nothing yet.
pub fn open_window(paths: Vec<PathBuf>, cx: &mut App) {
    open_window_with(paths, None, cx);
}

fn open_window_with(paths: Vec<PathBuf>, wish: Option<Wish>, cx: &mut App) {
    let sessions = crate::config::sessions_dir(&config::shared(cx).read(cx).data);
    let store = Store::new(&sessions)
        .inspect_err(|e| log::error!("the tabs of this window can't be kept: {e}"))
        .ok();
    let frame = frame::next(cx);
    show_window(store, frame, cx, move |workbench, window, cx| {
        workbench.begin(paths, wish, window, cx);
    });
}

/// Open the windows of the last run again, each with its folder, and those
/// that `paths` need beside them. A comparison the launch asked for goes to
/// the window opened last: windows open a little later, so it can't be
/// handed to one afterwards.
pub fn restore_windows(paths: Vec<PathBuf>, apart: bool, wish: Option<Wish>, cx: &mut App) {
    let sessions = crate::config::sessions_dir(&config::shared(cx).read(cx).data);
    let stores: Vec<(Store, Session)> = Store::all(&sessions)
        .into_iter()
        .filter_map(|store| Some((store.clone(), store.load()?)))
        .collect();
    let places = stores.iter().map(|(_, session)| receiving::Place {
        folder: session.folder.clone(),
        is_free: session.folder.is_none() && session.groups.iter().all(Vec::is_empty),
    });
    let front = stores.len().checked_sub(1);
    let mut shares = receiving::share(places.collect(), front, paths, apart);
    if stores.is_empty() && shares.is_empty() {
        shares.push((0, Vec::new()));
    }
    let there = stores.len();
    let fresh: Vec<Vec<PathBuf>> = shares
        .iter()
        .filter(|share| share.0 >= there)
        .map(|share| share.1.clone())
        .collect();
    let mut wish = wish;
    for (index, (store, session)) in stores.into_iter().enumerate() {
        let own = shares.iter_mut().find(|share| share.0 == index);
        let paths = own.map(|share| std::mem::take(&mut share.1));
        let then = (fresh.is_empty() && index + 1 == there)
            .then(|| wish.take())
            .flatten();
        show_window(Some(store), session.frame, cx, |workbench, window, cx| {
            workbench.begin(paths.unwrap_or_default(), then, window, cx);
        });
    }
    let count = fresh.len();
    for (index, paths) in fresh.into_iter().enumerate() {
        let then = (index + 1 == count).then(|| wish.take()).flatten();
        open_window_with(paths, then, cx);
    }
}

/// What the open windows show, without the Settings window.
fn workbenches(cx: &mut App) -> Vec<Entity<Workbench>> {
    let shown = |window: AnyWindowHandle, cx: &mut App| {
        let found = window.update(cx, |root, _, cx| {
            let view = root
                .downcast::<gpui_kit::base::Root>()
                .ok()?
                .read(cx)
                .view()
                .clone();
            view.downcast::<Workbench>().ok()
        });
        found.ok().flatten()
    };
    let windows = cx.windows();
    windows
        .into_iter()
        .filter_map(|window| shown(window, cx))
        .collect()
}

/// Delete old searches, messages of commits nobody made, and copies no window
/// needs. What the open windows show is kept.
pub(super) fn clear_kept(cx: &mut App) {
    let data = config::shared(cx).read(cx).data.clone();
    let windows = workbenches(cx);
    let used: Vec<Store> = windows
        .iter()
        .filter_map(|window| Some(window.read(cx).keeper.as_ref()?.store().clone()))
        .collect();
    Store::clear(&crate::config::sessions_dir(&data), &used);
    config::shelf(cx).open().clear();
    if let Err(e) = std::fs::remove_file(crate::config::folders_path(&data))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("the notes about folders can't be deleted: {e}");
    }
    for window in windows {
        window.update(cx, |this, cx| this.keep_again(cx));
    }
}

/// Open a window and hand its workbench to `begin`.
pub fn show_window(
    store: Option<Store>,
    frame: Option<Frame>,
    cx: &mut App,
    begin: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) {
    let scale = config::settings(cx).scale;
    let opening = Opening::new(frame, size(px(1280. * scale), px(820. * scale)), cx);
    let options = WindowOptions {
        window_bounds: Some(opening.bounds),
        display_id: opening.display,
        window_min_size: Some(size(px(720.), px(420.))),
        // The title bar is drawn by the app (spec 2.1); the title still names
        // the window to the taskbar.
        titlebar: Some(TitlebarOptions {
            title: Some(crate::config::PRODUCT_NAME.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(10.), px(10.))),
        }),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Workbench::new(store, window, cx))
    });
    cx.spawn(async move |cx| {
        let (window, workbench) = match task.await {
            Ok(opened) => opened,
            Err(e) => {
                log::error!("cannot open the window: {e}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        let _ = window.update(cx, |_, window, cx| {
            workbench.update(cx, |workbench, cx| begin(workbench, window, cx));
        });
    })
    .detach();
}

/// Pressing a button leaves the keys where they are: in the text, in a field.
/// Without this the window itself would take them.
pub(super) fn keep_focus(area: Div) -> Div {
    area.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        self.name_window(window, cx);
        let turn = self.turn_sidebar(cx);
        let closing = turn.is_some_and(|(shown, _)| !shown);
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(self.rail(cx))
            .when(self.sidebar || closing, |row| {
                row.child(self.moving_sidebar(turn, window, cx))
                    .child(self.sidebar_edge(cx))
            })
            .child(self.main_view(window, cx));
        let frame = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .map(keep_focus)
            .child(self.title_bar(window, cx))
            .child(body)
            .when(self.shows_status_bar(cx), |frame| {
                frame.child(self.status_bar(cx))
            })
            .children(self.note_card(window, cx))
            .child(self.notices_view(cx))
            .children(self.palette_view(window, cx))
            .children(self.dialog_view(window, cx));
        div()
            .id("workbench")
            .key_context("Workbench")
            .track_focus(&self.focus)
            .size_full()
            .bg(hsla(p.bg))
            .text_color(hsla(p.text))
            .font_family(".SystemUIFont")
            .text_size(u(12.))
            .on_action(cx.listener(|this, Run(cmd): &Run, window, cx| this.run(*cmd, window, cx)))
            .on_action(
                cx.listener(|this, Do(act): &Do, window, cx| this.act(act.clone(), window, cx)),
            )
            .on_mouse_move(cx.listener(Self::drag_moved))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.walk(false, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.walk(true, window, cx)),
            )
            // The button can come up over a view that keeps the event, or over
            // the line that is dragged, which hides the window from the pointer.
            .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.drag_ended(cx)))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drag_ended(cx)),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.open_paths(paths.paths().to_vec(), window, cx);
            }))
            .child(frame)
    }
}
