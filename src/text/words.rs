//! The words of a text, to offer them while others are typed (spec 6.4).

use std::ops::Range;

/// A word that is offered saves some typing.
const SHORTEST: usize = 4;
/// Longer ones are data.
const LONGEST: usize = 60;

pub fn is_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of a text once each, in the order of their letters with small and
/// capital ones alike.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words(Vec<(Box<str>, Box<str>)>);

impl Words {
    pub fn of(text: &str) -> Words {
        let mut words: Vec<(Box<str>, Box<str>)> = text
            .split(|c| !is_part(c))
            .filter(|word| {
                let is_name = word.starts_with(|c: char| c.is_alphabetic() || c == '_');
                is_name && word.len() >= SHORTEST && word.len() <= LONGEST
            })
            .map(|word| (word.to_lowercase().into(), word.into()))
            .collect();
        words.sort_unstable();
        words.dedup();
        Words(words)
    }

    /// The words that begin with these letters, apart from the word itself.
    pub fn beginning(&self, typed: &str) -> impl Iterator<Item = &str> {
        let letters = typed.to_lowercase();
        let from = self.0.partition_point(|word| *word.0 < *letters);
        let length = letters.len();
        self.0[from..]
            .iter()
            .take_while(move |word| word.0.starts_with(&letters))
            .filter(move |word| word.0.len() > length)
            .map(|word| &*word.1)
    }
}

/// The letters before the caret that a word begins with, when the caret stands
/// at the end of it.
pub fn typed(text: &str, caret: usize) -> Option<Range<usize>> {
    let (before, after) = text.split_at_checked(caret)?;
    if after.starts_with(is_part) {
        return None;
    }
    let length: usize = before
        .chars()
        .rev()
        .take_while(|c| is_part(*c))
        .map(char::len_utf8)
        .sum();
    let word = caret - length..caret;
    let is_name = text[word.clone()].starts_with(|c: char| c.is_alphabetic() || c == '_');
    is_name.then_some(word)
}

/// At most so many words, those of the first list before the others. What is
/// written with the same capital letters goes first in each.
pub fn offered<'a>(
    typed: &str,
    lists: impl IntoIterator<Item = &'a Words>,
    most: usize,
) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for words in lists {
        let (same, other): (Vec<&str>, Vec<&str>) = words
            .beginning(typed)
            .partition(|word| word.starts_with(typed));
        for word in same.into_iter().chain(other) {
            if found.len() == most {
                return found;
            }
            if !found.iter().any(|known| known == word) {
                found.push(word.to_string());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_taken_apart_into_its_words() {
        let words =
            Words::of("let saveStore = save_store(SaveAll); // save 12345 a_b журнал журнал");
        let of = |typed: &str| words.beginning(typed).collect::<Vec<_>>();
        assert_eq!(of("save"), ["save_store", "SaveAll", "saveStore"]);
        assert_eq!(of("Жур"), ["журнал"]);
        assert_eq!(of("1"), [""; 0]);
        assert_eq!(of("journal"), [""; 0]);
        let long = "x".repeat(LONGEST + 1);
        assert_eq!(Words::of(&long), Words::default());
    }

    #[test]
    fn letters_are_typed_at_the_end_of_a_word() {
        assert_eq!(typed("a.save", 6), Some(2..6));
        assert_eq!(typed("a.save", 4), None, "in the middle of one");
        assert_eq!(typed("a. ", 3), None);
        assert_eq!(typed("x = 12", 6), None, "a number");
        assert_eq!(typed("жур", 6), Some(0..6));
        assert_eq!(typed("жур", 1), None, "no place between letters");
    }

    #[test]
    fn the_own_file_and_the_same_letters_go_first() {
        let own = Words::of("SaveAll saved");
        let other = Words::of("saveStore saved Savings");
        let lists = [&own, &other];
        assert_eq!(
            offered("save", lists, 10),
            ["saved", "SaveAll", "saveStore"]
        );
        assert_eq!(offered("Sav", lists, 2), ["SaveAll", "saved"]);
        assert!(offered("nothing", lists, 10).is_empty());
    }
}
