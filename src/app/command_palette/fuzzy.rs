use std::cmp::Reverse;

const WORD_START: i64 = 12;
const CONSECUTIVE: i64 = 8;
const GAP_OPEN: i64 = 3;
const MAX_SCORE_CELLS: usize = 65_536;

/// Scores a subsequence, favoring word starts, consecutive matches, and smaller gaps.
pub(super) struct Label(Vec<Letter>);

struct Letter {
    character: char,
    word_start: bool,
}

impl Label {
    pub(super) fn new(text: &str) -> Self {
        let mut letters = Vec::with_capacity(text.len());
        let mut previous: Option<char> = None;
        for character in text.chars() {
            let word_start = previous.is_none_or(|previous| {
                !previous.is_alphanumeric() || (previous.is_lowercase() && character.is_uppercase())
            });
            for (index, folded) in character.to_lowercase().enumerate() {
                letters.push(Letter {
                    character: folded,
                    word_start: word_start && index == 0,
                });
            }
            previous = Some(character);
        }
        Self(letters)
    }

    pub(super) fn score(&self, term: &str) -> Option<i64> {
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
        }
        // Keep unusual names and pasted queries searchable without a large ranking pass.
        if self.0.len().saturating_mul(term.chars().count()) > MAX_SCORE_CELLS {
            return Some(first_match_score);
        }

        let mut previous = vec![None; self.0.len()];
        let mut current = previous.clone();
        for (depth, character) in term.chars().enumerate() {
            let mut separated: Option<i64> = None;
            for (index, letter) in self.0.iter().enumerate() {
                // Once a gap opens, each extra skipped letter costs one point.
                separated = separated.map(|score| score - 1).max(
                    index
                        .checked_sub(2)
                        .and_then(|before_gap| previous[before_gap])
                        .map(|score| score - GAP_OPEN - 1),
                );
                current[index] = if letter.character != character {
                    None
                } else if depth == 0 {
                    Some(i64::from(letter.word_start) * WORD_START - index as i64)
                } else {
                    let adjacent = index
                        .checked_sub(1)
                        .and_then(|before| previous[before])
                        .map(|score| score + CONSECUTIVE);
                    adjacent
                        .max(separated)
                        .map(|score| score + i64::from(letter.word_start) * WORD_START)
                };
            }
            std::mem::swap(&mut previous, &mut current);
        }
        previous.into_iter().flatten().max()
    }
}

pub(super) fn rank(
    label: &str,
    literal_label: &str,
    chord: &str,
    words: &[&str],
) -> Option<(usize, Reverse<i64>)> {
    let mut fuzzy = None;
    let mut count = 0;
    let mut score = 0;
    for word in words {
        if !literal_label.contains(word) && !chord.contains(word) {
            score += fuzzy.get_or_insert_with(|| Label::new(label)).score(word)?;
            count += 1;
        }
    }
    Some((count, Reverse(score)))
}
