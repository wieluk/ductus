//! Handwriting that was probably misread: when "important" is looked for, a line read as
//! "impertant" is suggested. The text itself stays as it was read.

use crate::{Hit, Index, Kind, Result, Scope, mark, rect_at};
use rusqlite::params_from_iter;
use std::time::{Duration, Instant};

/// Shorter words are too often one letter away from another one.
const MIN_LETTERS: usize = 8;
/// More suggestions than this would only be in the way.
const MOST: usize = 10;
/// In a big library half a word is found often: search ends here, not to keep typing waiting.
const MOST_LINES: usize = 20_000;
const MOST_TIME: Duration = Duration::from_millis(40);

/// The English words suggestions are made for, and those that are taken to be read correctly;
/// see `build-aux/word-list.py`.
const ENGLISH: &str = include_str!("../words/en.txt");

/// Words by bytes, one per line, names with a capital. Empty when there are none: then nothing is
/// suggested.
#[derive(Clone, Copy)]
pub(crate) struct Words(&'static str);

impl Words {
    pub fn english() -> Self {
        Self(ENGLISH)
    }

    #[cfg(test)]
    pub fn none() -> Self {
        Self("")
    }

    fn has(self, word: &str) -> bool {
        let (mut from, mut to) = (0, self.0.len());
        while from < to {
            // The line around the middle.
            let middle = from + (to - from) / 2;
            let before = &self.0.as_bytes()[from..middle];
            let start = before.iter().rposition(|b| *b == b'\n');
            let start = start.map_or(from, |i| from + i + 1);
            let rest = &self.0.as_bytes()[start..to];
            let end = rest.iter().position(|b| *b == b'\n');
            let end = end.map_or(to, |i| start + i);
            match self.0.as_bytes()[start..end].cmp(word.as_bytes()) {
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Less => from = end + 1,
                std::cmp::Ordering::Greater => to = start,
            }
        }
        false
    }

    /// `word` in small letters is a word or a name.
    fn knows(self, word: &str) -> bool {
        let mut name = word.to_owned();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        self.has(word) || self.has(&name)
    }
}

/// One letter was added, left out or taken for another.
fn one_edit(a: &[char], b: &[char]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let same = short.iter().zip(long).take_while(|(a, b)| a == b).count();
    match long.len() - short.len() {
        0 => same < short.len() && short[same + 1..] == long[same + 1..],
        1 => short[same..] == long[same + 1..],
        _ => false,
    }
}

/// The words of a line, without tags and other names with signs or digits in them.
fn plain_words(text: &str) -> impl Iterator<Item = &str> {
    let whole = |c: char| c.is_alphanumeric() || "#@_".contains(c);
    text.split(move |c| !whole(c))
        .filter(|w| !w.is_empty() && w.chars().all(char::is_alphabetic))
}

impl Index {
    /// Lines of handwriting with a word like the only one in `query`, which is no word itself.
    /// Lines that have the word are left out: `search` finds them.
    pub fn similar(&self, query: &str, scope: Scope, limit: usize) -> Result<Vec<Hit>> {
        let limit = limit.min(MOST);
        let wanted = query.trim().to_ascii_lowercase();
        let letters: Vec<char> = wanted.chars().collect();
        if limit == 0
            || matches!(scope, Scope::Names | Scope::Todos)
            || letters.len() < MIN_LETTERS
            || !letters.iter().all(char::is_ascii_lowercase)
            || !self.words.has(&wanted)
        {
            return Ok(Vec::new());
        }
        // A single wrong letter leaves one half as it is.
        let (first, second) = wanted.split_at(letters.len() / 2);
        let mut args = vec![format!("(\"{first}\" OR \"{second}\") NOT \"{wanted}\"")];
        let on_page = if let Scope::Page(path) = scope {
            args.push(path.to_owned());
            "AND rowid IN (SELECT entry FROM entry_paths WHERE path = ?2)"
        } else {
            ""
        };
        // What was written last comes first.
        let mut stmt = self.conn.prepare(&format!(
            "SELECT path, kind, page, x, y, w, h, text FROM entries
             WHERE entries MATCH ?1 {on_page} ORDER BY rowid DESC LIMIT {MOST_LINES}"
        ))?;
        let give_up = Instant::now() + MOST_TIME;
        let mut rows = stmt.query(params_from_iter(&args))?;
        let mut hits: Vec<Hit> = Vec::new();
        while hits.len() < limit
            && Instant::now() < give_up
            && let Some(r) = rows.next()?
        {
            if r.get_ref(1)?.as_str().ok() != Some(Kind::Ink.name()) {
                continue;
            }
            let text: String = r.get(7)?;
            let Some(word) = plain_words(&text).find(|word| {
                let word = word.to_lowercase();
                one_edit(&word.chars().collect::<Vec<_>>(), &letters) && !self.words.knows(&word)
            }) else {
                continue;
            };
            let hit = Hit {
                path: r.get(0)?,
                kind: Kind::Ink,
                page: r.get::<_, Option<i64>>(2)?.map(|p| p as usize),
                rect: rect_at(r, 3)?,
                snippet: mark(&text, &[word]),
            };
            if !hits.contains(&hit) {
                hits.push(hit);
            }
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_of_the_list_is_found_and_no_other() {
        let words = Words::english();
        let list: Vec<&str> = ENGLISH.lines().collect();
        assert!(list.len() > 50_000);
        assert!(list.is_sorted());
        assert!(list.iter().all(|w| words.has(w)));
        for no in ["", "a", "impertant", "zzzzzzzzz", "importan", "importantt"] {
            assert!(!words.has(no), "{no}");
        }
        assert!(words.knows("important") && words.knows("harrison"));
        assert!(!words.has("harrison"));
        assert!(!Words::none().knows("important"));
    }

    #[test]
    fn words_one_letter_apart() {
        let apart = |a: &str, b: &str| {
            let letters = |s: &str| s.chars().collect::<Vec<_>>();
            assert_eq!(
                one_edit(&letters(a), &letters(b)),
                one_edit(&letters(b), &letters(a))
            );
            one_edit(&letters(a), &letters(b))
        };
        for close in [
            "impertant",
            "mportant",
            "importan",
            "imporrtant",
            "importants",
            "ximportant",
            "impörtant",
        ] {
            assert!(apart("important", close), "{close}");
        }
        for far in ["important", "imoprtant", "importa", "import", ""] {
            assert!(!apart("important", far), "{far}");
        }
    }

    #[test]
    fn tags_and_names_with_signs_are_no_words() {
        let words: Vec<&str> =
            plain_words("the #impertant week_impertant im9ertant, impertant!").collect();
        assert_eq!(words, ["the", "impertant"]);
    }
}
