//! The lanes of the history graph (spec 8.6): which column each commit stands
//! in and which lines run through its row. A pure function over parents, fed
//! page by page; the lanes that go on below are kept between the pages.

/// A line in one half of a row, from its column at the top edge or the dot to
/// its column at the dot or the bottom edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub column: usize,
    pub colour: usize,
}

/// What one row of the graph draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// The column and the colour of the commit's dot.
    pub dot: usize,
    pub colour: usize,
    /// Lines that pass the commit by, straight down.
    pub through: Vec<Line>,
    /// Lines from the children above into the dot.
    pub into: Vec<Line>,
    /// Lines from the dot to the parents below.
    pub out: Vec<Line>,
}

impl Row {
    /// How many columns the row takes.
    pub fn width(&self) -> usize {
        [&self.through, &self.into, &self.out]
            .into_iter()
            .flatten()
            .map(|line| line.column)
            .chain([self.dot])
            .max()
            .unwrap_or(0)
            + 1
    }
}

#[derive(Clone, Debug)]
struct Lane {
    /// The commit this lane leads to.
    to: String,
    colour: usize,
}

/// The lanes open below the last commit that was placed.
#[derive(Clone, Debug, Default)]
pub struct Lanes {
    open: Vec<Option<Lane>>,
    colours: usize,
}

impl Lanes {
    /// Place the next commit. Commits come children first.
    pub fn place(&mut self, hash: &str, parents: &[String]) -> Row {
        let waiting: Vec<usize> = (0..self.open.len())
            .filter(|column| {
                self.open[*column]
                    .as_ref()
                    .is_some_and(|lane| lane.to == hash)
            })
            .collect();
        // A commit nobody waits for is the tip of a branch.
        let dot = waiting.first().copied().unwrap_or_else(|| self.free());
        let colour = match waiting.first() {
            Some(column) => self.open[*column].as_ref().map_or(0, |lane| lane.colour),
            None => self.next_colour(),
        };
        let into = waiting
            .iter()
            .filter_map(|column| {
                self.open[*column].as_ref().map(|lane| Line {
                    column: *column,
                    colour: lane.colour,
                })
            })
            .collect();
        for column in &waiting {
            self.open[*column] = None;
        }
        let through = self
            .open
            .iter()
            .enumerate()
            .filter_map(|(column, lane)| {
                lane.as_ref().map(|lane| Line {
                    column,
                    colour: lane.colour,
                })
            })
            .collect();
        let mut out = Vec::new();
        for (index, parent) in parents.iter().enumerate() {
            if index == 0 {
                // The first parent goes on in the same column, so a branch is
                // one straight line of one colour down to where it began, even
                // when another lane leads to the same commit.
                self.put(dot, parent, colour);
                out.push(Line {
                    column: dot,
                    colour,
                });
                continue;
            }
            let known = self.open.iter().enumerate().find_map(|(column, lane)| {
                let lane = lane.as_ref().filter(|lane| lane.to == *parent)?;
                Some(Line {
                    column,
                    colour: lane.colour,
                })
            });
            out.push(known.unwrap_or_else(|| {
                let line = Line {
                    column: self.free(),
                    colour: self.next_colour(),
                };
                self.put(line.column, parent, line.colour);
                line
            }));
        }
        while self.open.last().is_some_and(Option::is_none) {
            self.open.pop();
        }
        Row {
            dot,
            colour,
            through,
            into,
            out,
        }
    }

    fn free(&self) -> usize {
        self.open
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.open.len())
    }

    fn put(&mut self, column: usize, to: &str, colour: usize) {
        if column >= self.open.len() {
            self.open.resize(column + 1, None);
        }
        self.open[column] = Some(Lane {
            to: to.to_string(),
            colour,
        });
    }

    fn next_colour(&mut self) -> usize {
        self.colours += 1;
        self.colours - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Place commits written as "child: parent parent".
    fn rows(history: &[&str]) -> Vec<Row> {
        let mut lanes = Lanes::default();
        history
            .iter()
            .map(|line| {
                let (hash, parents) = line.split_once(':').unwrap();
                let parents: Vec<String> = parents.split_whitespace().map(String::from).collect();
                lanes.place(hash, &parents)
            })
            .collect()
    }

    fn dots(rows: &[Row]) -> Vec<usize> {
        rows.iter().map(|row| row.dot).collect()
    }

    fn columns(lines: &[Line]) -> Vec<usize> {
        lines.iter().map(|line| line.column).collect()
    }

    #[test]
    fn a_straight_history_is_one_line() {
        let rows = rows(&["c: b", "b: a", "a:"]);
        assert_eq!(dots(&rows), [0, 0, 0]);
        assert!(rows[0].into.is_empty() && rows[2].out.is_empty());
        assert!(rows.iter().all(|row| row.width() == 1 && row.colour == 0));
    }

    #[test]
    fn a_merged_branch_leaves_and_returns() {
        // m merges b into a's line.
        let rows = rows(&["m: a b", "b: r", "a: r", "r:"]);
        assert_eq!(dots(&rows), [0, 1, 0, 0]);
        assert_eq!(columns(&rows[0].out), [0, 1]);
        assert_eq!(columns(&rows[1].through), [0]);
        assert_eq!(columns(&rows[3].into), [0, 1]);
        assert_ne!(rows[0].colour, rows[1].colour);
        assert_eq!(rows[1].width(), 2);
    }

    #[test]
    fn several_parents_open_several_lanes() {
        let rows = rows(&["m: a b c", "a: r", "b: r", "c: r", "r:"]);
        assert_eq!(columns(&rows[0].out), [0, 1, 2]);
        assert_eq!(columns(&rows[4].into), [0, 1, 2]);
        assert_eq!(rows[4].width(), 3);
    }

    #[test]
    fn crossing_merges_share_the_lanes_there_are() {
        let rows = rows(&["x: a b", "y: b a", "a: r", "b: r", "r:"]);
        // y goes down in its own column and joins the lane of its other parent.
        assert_eq!(rows[1].dot, 2);
        assert_eq!(columns(&rows[1].out), [2, 0]);
        assert_eq!(columns(&rows[3].into), [1, 2]);
        assert_eq!(dots(&rows), [0, 2, 0, 1, 0]);
    }

    #[test]
    fn a_freed_column_is_used_again() {
        let rows = rows(&["m: a b", "b:", "a: r", "tip: r", "r:"]);
        assert_eq!(rows[3].dot, 1);
        assert_eq!(columns(&rows[4].into), [0, 1]);
    }

    #[test]
    fn a_cut_history_leaves_its_lanes_open() {
        // A shallow clone: the parent of the last commit is not there.
        let rows = rows(&["c: b", "b: a"]);
        assert_eq!(columns(&rows[1].out), [0]);
    }

    #[test]
    fn pages_fit_together() {
        let history = ["m: a b", "b: c", "a: c", "c: d", "d:"];
        let whole = rows(&history);
        let mut lanes = Lanes::default();
        let mut paged = Vec::new();
        for page in history.chunks(2) {
            for line in page {
                let (hash, parents) = line.split_once(':').unwrap();
                let parents: Vec<String> = parents.split_whitespace().map(String::from).collect();
                paged.push(lanes.place(hash, &parents));
            }
            lanes = lanes.clone();
        }
        assert_eq!(paged, whole);
    }
}
