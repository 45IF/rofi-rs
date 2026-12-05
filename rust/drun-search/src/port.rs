//! Prepared prefix search and Levenshtein ranking for Rofi's drun mode.
//! Based on upstream Rofi behavior. See rust/reference/drun/LICENSE.rofi for attribution.

#![forbid(unsafe_code)]

use regex_syntax::{
    Parser,
    hir::{Class, ClassUnicode, ClassUnicodeRange, HirKind},
};
use std::{collections::HashMap, sync::LazyLock};

const FIELD_SEPARATOR: char = '\u{1f}';

// PCRE2 with Unicode properties, as used by GLib.
static WORD_CHARS: LazyLock<Option<ClassUnicode>> = LazyLock::new(|| {
    match Parser::new()
        .parse(r"[\p{L}\p{N}\p{Mn}\p{Pc}]")
        .ok()?
        .into_kind()
    {
        HirKind::Class(Class::Unicode(class)) => Some(class),
        _ => None,
    }
});

fn is_word(character: char) -> bool {
    if character.is_ascii() {
        return character.is_ascii_alphanumeric() || character == '_';
    }
    WORD_CHARS.as_ref().is_some_and(|class| {
        let ranges = class.ranges();
        let index = ranges.partition_point(|range| range.end() < character);
        ranges
            .get(index)
            .is_some_and(|range| range.start() <= character)
    })
}

fn fold(character: char) -> char {
    if character.is_ascii() {
        return character.to_ascii_uppercase();
    }
    let mut class = ClassUnicode::new([ClassUnicodeRange::new(character, character)]);
    let _ = class.try_case_fold_simple();
    class
        .ranges()
        .first()
        .map_or(character, ClassUnicodeRange::start)
}

struct Field {
    folded: String,
    boundaries: Vec<(usize, bool)>,
}

impl Field {
    fn new(text: &str) -> Self {
        let mut folded = String::with_capacity(text.len());
        let mut boundaries = Vec::new();
        let mut previous = false;
        for character in text.chars() {
            let word = is_word(character);
            if word != previous {
                boundaries.push((folded.len(), word));
            }
            folded.push(fold(character));
            previous = word;
        }
        if previous {
            boundaries.push((folded.len(), false));
        }
        Self { folded, boundaries }
    }

    fn matches(&self, token: &Token) -> bool {
        if token.literal.is_empty() {
            return !self.boundaries.is_empty();
        }
        self.boundaries.iter().any(|&(offset, word)| {
            word == token.starts_with_word && self.folded[offset..].starts_with(&token.literal)
        })
    }
}

struct Token {
    literal: String,
    negate: bool,
    starts_with_word: bool,
}

impl Token {
    fn new(word: &str) -> Self {
        let (literal, negate) = word
            .strip_prefix('-')
            .map_or((word, false), |rest| (rest, true));
        Self {
            literal: literal.chars().map(fold).collect(),
            negate,
            starts_with_word: literal.chars().next().is_some_and(is_word),
        }
    }
}

fn lowercase(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

struct Distance {
    query: Vec<char>,
    ascii_masks: [u64; 128],
    unicode_masks: HashMap<char, u64>,
}

impl Distance {
    fn new(query: &str) -> Self {
        let query: Vec<_> = query.chars().map(lowercase).collect();
        let mut ascii_masks = [0; 128];
        let mut unicode_masks = HashMap::new();
        if query.len() <= u64::BITS as usize {
            for (offset, &character) in query.iter().enumerate() {
                let mask = if character.is_ascii() {
                    &mut ascii_masks[character as usize]
                } else {
                    unicode_masks.entry(character).or_default()
                };
                *mask |= 1 << offset;
            }
        }
        Self {
            query,
            ascii_masks,
            unicode_masks,
        }
    }

    fn score(&self, name: &[char]) -> usize {
        match self.query.len() {
            0 => 0,
            1..=64 => self.short_distance(name),
            _ => self.long_distance(name),
        }
    }

    // Myers bit-vector recurrence. Each bit represents one row of the edit-distance matrix.
    fn short_distance(&self, name: &[char]) -> usize {
        let mut positive = !0u64;
        let mut negative = 0u64;
        let mut score = self.query.len();
        let high_bit = 1 << (score - 1);
        for &character in name {
            let equal = if character.is_ascii() {
                self.ascii_masks[character as usize]
            } else {
                self.unicode_masks.get(&character).copied().unwrap_or(0)
            };
            let vertical = equal | negative;
            let horizontal = ((equal & positive).wrapping_add(positive) ^ positive) | equal;
            let add = negative | !(horizontal | positive);
            let subtract = positive & horizontal;
            score += usize::from(add & high_bit != 0);
            score -= usize::from(subtract & high_bit != 0);
            let add = (add << 1) | 1;
            let subtract = subtract << 1;
            positive = subtract | !(vertical | add);
            negative = add & vertical;
        }
        score
    }

    fn long_distance(&self, name: &[char]) -> usize {
        let mut column: Vec<_> = (0..=self.query.len()).collect();
        for (row, &right) in name.iter().enumerate() {
            let mut diagonal = row;
            column[0] = row + 1;
            for (index, &left) in self.query.iter().enumerate() {
                let upper = column[index + 1];
                column[index + 1] =
                    (diagonal + usize::from(left != right)).min(1 + upper.min(column[index]));
                diagonal = upper;
            }
        }
        column[self.query.len()]
    }
}

/// Searchable fields and lowercase display names retained across queries.
pub struct SearchIndex {
    entries: Vec<Entry>,
}

struct Entry {
    name: Vec<char>,
    fields: Vec<Field>,
}

impl Entry {
    fn new(name: &str, fields: &str) -> Self {
        Self {
            name: name.chars().map(lowercase).collect(),
            fields: std::iter::once(name)
                .chain(fields.split(FIELD_SEPARATOR))
                .filter(|field| !field.is_empty())
                .map(Field::new)
                .collect(),
        }
    }

    fn score(&self, tokens: &[Token], distance: &Distance) -> Option<usize> {
        tokens
            .iter()
            .all(|token| self.fields.iter().any(|field| field.matches(token)) != token.negate)
            .then(|| distance.score(&self.name))
    }
}

impl SearchIndex {
    /// Each pair holds the display name and the remaining Rofi search fields, separated by U+001F.
    pub fn new<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(name, fields)| Entry::new(name, fields))
            .collect();
        Self { entries }
    }

    /// Return matching row indices, with equal scores in catalog order.
    pub fn rank(&self, query: &str) -> Vec<usize> {
        if query.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let tokens = parse_query(query);
        let distance = Distance::new(query);
        let mut matches: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry.score(&tokens, &distance).map(|score| (score, index))
            })
            .collect();
        matches.sort_unstable();
        matches.into_iter().map(|(_, index)| index).collect()
    }
}

fn parse_query(query: &str) -> Vec<Token> {
    query
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(Token::new)
        .collect()
}

pub fn drun_score(
    query: Option<&[u8]>,
    name: Option<&[u8]>,
    fields: Option<&[u8]>,
) -> std::ffi::c_int {
    let [Some(query), Some(name), Some(fields)] =
        [query, name, fields].map(|input| input.and_then(|bytes| std::str::from_utf8(bytes).ok()))
    else {
        return -2;
    };
    let entry = Entry::new(name, fields);
    let tokens = parse_query(query);
    entry
        .score(&tokens, &Distance::new(query))
        .map_or(-1, |score| i32::try_from(score).unwrap_or(i32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_vectors_agree_with_dynamic_programming() {
        for query in ["a", "élan", "STRASSE", "Ä", &"ax".repeat(32)] {
            let distance = Distance::new(query);
            for name in ["", "école", "Straße", "strasse", "a", &"ba".repeat(50)] {
                let name: Vec<_> = name.chars().map(lowercase).collect();
                assert_eq!(
                    distance.short_distance(&name),
                    distance.long_distance(&name)
                );
            }
        }
    }
}
