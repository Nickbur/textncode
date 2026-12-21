//! The details of a commit in the graph: below the commits or beside them,
//! with edges that are dragged and sizes that are kept.

use super::*;
use crate::settings::CommitPanel;

const COMMIT: &str = "commit.Restore the ledger after a crash";

/// The parts of the graph as they are drawn.
struct Parts {
    commits: Bounds<Pixels>,
    details: Bounds<Pixels>,
    about: Bounds<Pixels>,
    files: Bounds<Pixels>,
}

impl Window {
    fn graph() -> Window {
        let mut window = Window::project("");
        window.run(Cmd::History);
        window.click(COMMIT);
        window
    }

    fn parts(&mut self) -> Parts {
        Parts {
            commits: self.place("history.commits"),
            details: self.place("details"),
            about: self.place("details.about"),
            files: self.place("details.files"),
        }
    }

    fn pull(&mut self, grip: &'static str, x: f32, y: f32) {
        let edge = self.place(grip).center();
        self.drag(edge, edge + point(px(x), px(y)));
    }

    fn panel(&mut self) -> CommitPanel {
        self.settings().commit_panel
    }

    /// The button that puts the details into the other place.
    fn turn(&mut self) {
        let is_aside = self.panel().aside;
        self.click(if is_aside {
            "history.below"
        } else {
            "history.aside"
        });
        assert_ne!(self.panel().aside, is_aside);
    }
}

fn near(one: impl Into<f32>, other: impl Into<f32>) -> bool {
    (one.into() - other.into()).abs() < 3.
}

#[test]
fn the_details_stand_below_the_commits_or_beside_them() {
    let mut window = Window::graph();
    let below = window.parts();
    assert!(near(below.commits.bottom(), below.details.top()));
    assert!(near(below.commits.size.width, below.details.size.width));
    assert!(near(below.about.right(), below.files.left()));
    assert!(near(below.about.top(), below.files.top()));
    window.turn();
    let aside = window.parts();
    assert!(near(aside.commits.right(), aside.details.left()));
    assert!(near(aside.commits.size.height, aside.details.size.height));
    assert!(near(aside.about.bottom(), aside.files.top()));
    assert!(near(aside.about.left(), aside.files.left()));
    assert!(near(aside.details.size.width, px(420.)));
    assert!(window.is_drawn(COMMIT), "the chosen commit is in sight");
    window.turn();
    assert!(near(window.parts().details.top(), below.details.top()));
}

#[test]
fn both_edges_are_dragged_in_both_places_and_stay_so() {
    let mut window = Window::graph();
    let before = window.parts();
    window.pull("details-grip", 0., -90.);
    window.pull("about-grip", 120., 0.);
    let below = window.parts();
    assert!(near(
        below.details.size.height,
        before.details.size.height + px(90.)
    ));
    assert!(near(
        below.about.size.width,
        before.about.size.width + px(120.)
    ));
    window.turn();
    let before = window.parts();
    window.pull("details-grip", -70., 0.);
    window.pull("about-grip", 0., 60.);
    let aside = window.parts();
    assert!(near(
        aside.details.size.width,
        before.details.size.width + px(70.)
    ));
    assert!(near(
        aside.about.size.height,
        before.about.size.height + px(60.)
    ));
    let kept = window.panel();

    let mut window = window.again();
    assert_eq!(window.panel(), kept);
    window.run(Cmd::History);
    window.click(COMMIT);
    let again = window.parts();
    assert!(near(again.details.size.width, aside.details.size.width));
    assert!(near(again.about.size.height, aside.about.size.height));
    window.turn();
    let again = window.parts();
    assert!(near(again.details.size.height, below.details.size.height));
    assert!(near(again.about.size.width, below.about.size.width));
}

#[test]
fn no_part_is_dragged_out_of_sight() {
    let mut window = Window::graph();
    for _ in 0..2 {
        let aside = window.panel().aside;
        for far in [-5000., 5000.] {
            window.pull("details-grip", far, far);
            window.pull("about-grip", far, far);
            let parts = window.parts();
            let length = |part: Bounds<Pixels>, down: bool| {
                f32::from(if down {
                    part.size.height
                } else {
                    part.size.width
                })
            };
            assert!(length(parts.commits, !aside) >= 119., "{far}");
            assert!(length(parts.details, !aside) >= 119., "{far}");
            assert!(length(parts.about, aside) >= 30., "{far}");
            assert!(length(parts.files, aside) >= 30., "{far}");
        }
        window.turn();
    }
}

#[test]
fn a_small_window_shows_both_parts_whole() {
    let mut window = Window::graph();
    window.set(|settings| {
        settings.commit_panel = CommitPanel {
            aside: true,
            height: 2000.,
            width: 2000.,
            ..CommitPanel::default()
        };
    });
    assert!(near(window.parts().commits.size.width, 440_f32));
    window.cx.simulate_resize(size(px(900.), px(600.)));
    window.settle();
    let parts = window.parts();
    assert!(near(parts.details.size.width, CommitPanel::LEAST_WIDTH));
    assert!(near(parts.details.right(), px(900.)), "nothing is cut off");
    let message = window.place("message.Restore the ledger after a crash");
    assert!(message.size.width >= px(90.));
    let hash = window.place("hash.Restore the ledger after a crash");
    assert!(hash.right() <= parts.commits.right());
    window.turn();
    let parts = window.parts();
    assert!(near(parts.commits.size.height, 120_f32));
    assert!(
        near(parts.details.bottom(), px(600. - 26.)),
        "above the status bar"
    );
}
