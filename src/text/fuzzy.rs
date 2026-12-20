//! The matching of the file finder and the command palette (spec 6.3): the
//! letters of the query in order, the better the closer together.

/// How well a candidate fits and which of its bytes were matched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    pub score: i32,
    pub at: Vec<usize>,
}

/// Fit `query` to a path or a label. The file name counts more than the
/// folders, so "journal" finds `buffer/journal.rs` before `journal/mod.rs`.
pub fn fit(query: &str, candidate: &str) -> Option<Fit> {
    fit_letters(&letters_of(query), candidate)
}

fn letters_of(query: &str) -> Vec<char> {
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .map(|c| if c == '\\' { '/' } else { c })
        .collect()
}

fn fit_letters(letters: &[char], candidate: &str) -> Option<Fit> {
    if letters.is_empty() {
        return Some(Fit {
            score: 0,
            at: Vec::new(),
        });
    }
    if !holds(letters, candidate) {
        return None;
    }
    let name = candidate.rfind('/').map_or(0, |at| at + 1);
    let in_name = run(letters, &candidate[name..]).map(|fit| Fit {
        score: fit.score + 100,
        at: fit.at.into_iter().map(|at| at + name).collect(),
    });
    in_name.or_else(|| run(letters, candidate))
}

/// Whether the letters are there at all, in their order. Most candidates fail
/// here, before anything is counted.
fn holds(letters: &[char], candidate: &str) -> bool {
    let mut rest = candidate.chars();
    letters.iter().all(|letter| {
        rest.any(|c| {
            if c.is_ascii() {
                c.to_ascii_lowercase() == *letter
            } else {
                c.to_lowercase().eq([*letter])
            }
        })
    })
}

fn run(letters: &[char], candidate: &str) -> Option<Fit> {
    let places: Vec<(usize, char)> = candidate.char_indices().collect();
    let same = |index: usize, letter: char| places[index].1.to_lowercase().eq([letter]);
    let starts_word = |index: usize| {
        index == 0 || {
            let (before, here) = (places[index - 1].1, places[index].1);
            !before.is_alphanumeric() || (before.is_lowercase() && here.is_uppercase())
        }
    };
    // Every place the first letter can stand is tried: the first one is often
    // far from the rest of the word.
    (0..places.len())
        .filter(|start| same(*start, letters[0]))
        .filter_map(|start| {
            let mut at = vec![start];
            let mut score = if starts_word(start) { 12 } else { 0 };
            for letter in &letters[1..] {
                let last = at[at.len() - 1];
                let next = (last + 1..places.len()).find(|index| same(*index, *letter))?;
                score += if next == last + 1 {
                    10
                } else if starts_word(next) {
                    8
                } else {
                    -((next - last).min(6) as i32)
                };
                at.push(next);
            }
            // Of two equal fits the shorter name is the likelier one.
            score -= (places.len() - letters.len()).min(40) as i32 / 4;
            Some(Fit {
                score,
                at: at.into_iter().map(|index| places[index].0).collect(),
            })
        })
        .max_by_key(|fit| fit.score)
}

/// The candidates that fit, the best first; equal ones keep their order.
pub fn rank<'a>(query: &str, candidates: impl Iterator<Item = &'a str>) -> Vec<(usize, Fit)> {
    /// Fewer than these are done before a thread has started.
    const SHARE: usize = 8_000;
    let letters = letters_of(query);
    let candidates: Vec<&str> = candidates.collect();
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get());
    let share = candidates.len().div_ceil(threads).max(SHARE);
    let fits_of = |start: usize, part: &[&str]| -> Vec<(usize, Fit)> {
        let fits = part.iter().enumerate().filter_map(|(index, candidate)| {
            fit_letters(&letters, candidate).map(|fit| (start + index, fit))
        });
        fits.collect()
    };
    let mut fits: Vec<(usize, Fit)> = if candidates.len() <= share {
        fits_of(0, &candidates)
    } else {
        std::thread::scope(|scope| {
            let parts: Vec<_> = candidates
                .chunks(share)
                .enumerate()
                .map(|(index, part)| scope.spawn(move || fits_of(index * share, part)))
                .collect();
            let joined = parts
                .into_iter()
                .map(|part| part.join().expect("no part panics"));
            joined.flatten().collect()
        })
    };
    fits.sort_by_key(|(_, fit)| std::cmp::Reverse(fit.score));
    fits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(query: &str, paths: &[&'a str]) -> Option<&'a str> {
        rank(query, paths.iter().copied())
            .first()
            .map(|(index, _)| paths[*index])
    }

    #[test]
    fn the_file_name_counts_more_than_its_folders() {
        let paths = [
            "journal/mod.rs",
            "src/buffer/journal.rs",
            "src/json/normal.rs",
        ];
        assert_eq!(best("journal", &paths), Some("src/buffer/journal.rs"));
        assert_eq!(best("jou/mod", &paths), Some("journal/mod.rs"));
        assert_eq!(best("xyz", &paths), None);
    }

    #[test]
    fn first_letters_of_words_find_a_name() {
        let labels = ["Go to Line", "Toggle Word Wrap", "Show History"];
        assert_eq!(best("tww", &labels), Some("Toggle Word Wrap"));
        assert_eq!(best("gtl", &labels), Some("Go to Line"));
        assert_eq!(
            best("readme", &["src/tree_adme.rs", "README.md"]),
            Some("README.md")
        );
    }

    #[test]
    fn the_matched_letters_are_known_by_their_place() {
        let found = fit("sto", "src/session/store.rs").unwrap();
        assert_eq!(found.at, [12, 13, 14]);
        assert_eq!(fit("é", "café.txt").unwrap().at, [3]);
        assert_eq!(fit(r"src\sto", "src/store.rs").unwrap().at.len(), 7);
    }

    #[test]
    fn an_empty_query_keeps_everything_in_order() {
        let order: Vec<usize> = rank("  ", ["b", "a", "c"].into_iter())
            .into_iter()
            .map(|(index, _)| index)
            .collect();
        assert_eq!(order, [0, 1, 2]);
    }

    #[test]
    fn a_long_list_is_ranked_as_a_short_one() {
        let names: Vec<String> = (0..30_000).map(|number| format!("berth{number}")).collect();
        let found = rank("berth29999", names.iter().map(String::as_str));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 29_999);
        let all = rank("b", names.iter().map(String::as_str));
        assert_eq!(all.len(), names.len(), "nothing is left out");
        let order: Vec<usize> = all.iter().take(3).map(|(index, _)| *index).collect();
        assert_eq!(order, [0, 1, 2], "equal ones keep their order");
    }
}
