use std::{cmp::Reverse, ops::Range};

const WORD_START: i64 = 12;
const CONSECUTIVE: i64 = 8;
const GAP_OPEN: i64 = 3;
const MAX_SCORE_CELLS: usize = 65_536;

/// Scores a subsequence, favoring word starts, consecutive matches, and smaller gaps.
pub(super) struct Label(Vec<Letter>);

struct Letter {
    character: char,
    word_start: bool,
    source: Range<usize>,
}

impl Label {
    pub(super) fn new(text: &str) -> Self {
        let mut letters = Vec::with_capacity(text.len());
        let mut previous: Option<char> = None;
        for (offset, character) in text.char_indices() {
            let word_start = previous.is_none_or(|previous| {
                !previous.is_alphanumeric() || (previous.is_lowercase() && character.is_uppercase())
            });
            for (index, folded) in character.to_lowercase().enumerate() {
                letters.push(Letter {
                    character: folded,
                    word_start: word_start && index == 0,
                    source: offset..offset + character.len_utf8(),
                });
            }
            previous = Some(character);
        }
        Self(letters)
    }

    fn score(&self, term: &str, ranges: Option<&mut Vec<Range<usize>>>) -> Option<i64> {
        let width = self.0.len();
        let length = term.chars().count();
        let cells = width.saturating_mul(length);
        let approximate = cells > MAX_SCORE_CELLS;
        let mut greedy_ranges = Vec::new();
        let mut letters = self.0.iter().enumerate();
        let mut first_match_score = 0;
        let mut previous_index = None;
        for character in term.chars() {
            let (index, letter) = letters.find(|(_, letter)| letter.character == character)?;
            let spacing = previous_index.map_or(-(index as i64), |previous| {
                let skipped = index - previous - 1;
                if skipped == 0 {
                    CONSECUTIVE
                } else {
                    -GAP_OPEN - skipped as i64
                }
            });
            first_match_score += i64::from(letter.word_start) * WORD_START + spacing;
            previous_index = Some(index);
            if approximate && ranges.is_some() {
                greedy_ranges.push(letter.source.clone());
            }
        }
        // Keep unusual names and pasted queries searchable without a large ranking pass.
        if approximate {
            if let Some(ranges) = ranges {
                ranges.extend(greedy_ranges);
            }
            return Some(first_match_score);
        }

        let mut trace = ranges.as_ref().map(|_| vec![0; cells]);
        let mut previous = vec![None; width];
        let mut current = previous.clone();
        for (depth, character) in term.chars().enumerate() {
            let mut separated: Option<(i64, usize)> = None;
            for (index, letter) in self.0.iter().enumerate() {
                // Once a gap opens, each extra skipped letter costs one point.
                separated = separated.map(|(score, from)| (score - 1, from)).max(
                    index.checked_sub(2).and_then(|before| {
                        previous[before].map(|score| (score - GAP_OPEN - 1, before))
                    }),
                );
                current[index] = if letter.character != character {
                    None
                } else if depth == 0 {
                    Some(i64::from(letter.word_start) * WORD_START - index as i64)
                } else {
                    let adjacent = index.checked_sub(1).and_then(|before| {
                        previous[before].map(|score| (score + CONSECUTIVE, before))
                    });
                    adjacent.max(separated).map(|(score, from)| {
                        if let Some(trace) = &mut trace {
                            trace[depth * width + index] = from;
                        }
                        score + i64::from(letter.word_start) * WORD_START
                    })
                };
            }
            std::mem::swap(&mut previous, &mut current);
        }
        let (mut index, score) = previous
            .into_iter()
            .enumerate()
            .filter_map(|(index, score)| score.map(|score| (index, score)))
            .max_by_key(|&(index, score)| (score, Reverse(index)))?;
        if let (Some(ranges), Some(trace)) = (ranges, trace) {
            for depth in (0..length).rev() {
                ranges.push(self.0[index].source.clone());
                index = trace[depth * width + index];
            }
        }
        Some(score)
    }

    fn mark_literal(&self, folded: &str, start: usize, term: &str, ranges: &mut Vec<Range<usize>>) {
        let first = folded[..start].chars().count();
        let letters = self.0.iter().skip(first).take(term.chars().count());
        ranges.extend(letters.map(|letter| letter.source.clone()));
    }
}

pub(super) fn rank(
    label: &str,
    literal_label: &str,
    chord: &str,
    words: &[&str],
    can_fuzz: impl Fn(&str) -> bool,
) -> Option<(usize, Reverse<i64>)> {
    let mut fuzzy = None;
    rank_terms(
        words,
        can_fuzz,
        |word| literal_label.contains(word) || chord.contains(word),
        |word| {
            fuzzy
                .get_or_insert_with(|| Label::new(label))
                .score(word, None)
        },
    )
}

pub(in crate::app) fn can_abbreviate_name(word: &str) -> bool {
    word.chars().all(char::is_alphanumeric) && word.chars().any(char::is_alphabetic)
}

pub(in crate::app) fn rank_names<'a>(
    names: impl Iterator<Item = &'a str>,
    address: &str,
    words: &[&str],
) -> Option<(usize, Reverse<i64>)> {
    let names: Vec<_> = names.collect();
    let literals: Vec<_> = names.iter().map(|name| name.to_lowercase()).collect();
    let address = address.to_lowercase();
    let mut labels = None;
    rank_terms(
        words,
        can_abbreviate_name,
        |word| address.contains(word) || literals.iter().any(|name| name.contains(word)),
        |word| {
            let labels = labels.get_or_insert_with(|| {
                names
                    .iter()
                    .map(|name| Label::new(name))
                    .collect::<Vec<_>>()
            });
            labels
                .iter()
                .filter_map(|label| label.score(word, None))
                .max()
        },
    )
}

fn rank_terms(
    words: &[&str],
    can_fuzz: impl Fn(&str) -> bool,
    matches_literal: impl Fn(&str) -> bool,
    mut score_term: impl FnMut(&str) -> Option<i64>,
) -> Option<(usize, Reverse<i64>)> {
    let mut count = 0;
    let mut score = 0;
    for word in words {
        if !matches_literal(word) {
            if !can_fuzz(word) {
                return None;
            }
            score += score_term(word)?;
            count += 1;
        }
    }
    Some((count, Reverse(score)))
}

pub(super) fn highlights(label: &str, chord: &str, words: &[&str]) -> [Vec<Range<usize>>; 2] {
    let literal_label = label.to_lowercase();
    let literal_chord = chord.to_lowercase();
    let mut label_letters = None;
    let mut chord_letters = None;
    let mut label_ranges = Vec::new();
    let mut chord_ranges = Vec::new();
    for word in words {
        if let Some(start) = literal_label.find(word) {
            label_letters
                .get_or_insert_with(|| Label::new(label))
                .mark_literal(&literal_label, start, word, &mut label_ranges);
        } else if let Some(start) = literal_chord.find(word) {
            chord_letters
                .get_or_insert_with(|| Label::new(chord))
                .mark_literal(&literal_chord, start, word, &mut chord_ranges);
        } else {
            let _ = label_letters
                .get_or_insert_with(|| Label::new(label))
                .score(word, Some(&mut label_ranges));
        }
    }
    [label_ranges, chord_ranges]
}
