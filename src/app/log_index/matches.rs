const WORD_BITS: usize = u64::BITS as usize;

#[test]
fn last_match_handles_empty_sparse_and_partial_words() {
    assert_eq!(MatchLines::new(0).last(), None);
    let mut hits = MatchLines::new(20001);
    assert_eq!(hits.last(), None);
    for line in [0, 63, 64, 897, 20000] {
        hits.insert(line);
        assert_eq!(hits.last(), Some(line));
    }
}

/// Store one bit per captured log line even when a query matches the entire file.
pub(in crate::app) struct MatchLines {
    words: Vec<u64>,
    count: usize,
}

impl MatchLines {
    pub(in crate::app) fn new(lines: usize) -> Self {
        Self {
            words: vec![0; lines.div_ceil(WORD_BITS)],
            count: 0,
        }
    }

    pub(in crate::app) fn insert(&mut self, line: usize) {
        let bit = 1 << (line % WORD_BITS);
        let word = &mut self.words[line / WORD_BITS];
        self.count += usize::from(*word & bit == 0);
        *word |= bit;
    }

    pub(in crate::app) fn len(&self) -> usize {
        self.count
    }

    pub(in crate::app) fn contains(&self, line: usize) -> bool {
        self.words
            .get(line / WORD_BITS)
            .is_some_and(|word| word & (1 << (line % WORD_BITS)) != 0)
    }

    pub(in crate::app) fn first(&self) -> Option<usize> {
        self.next_from(0)
    }

    pub(in crate::app) fn last(&self) -> Option<usize> {
        self.adjacent(self.words.len() * WORD_BITS, false)
    }

    pub(in crate::app) fn adjacent(&self, line: usize, forward: bool) -> Option<usize> {
        if forward {
            return self.next_from(line + 1);
        }
        let before = line.checked_sub(1)?;
        let block = before / WORD_BITS;
        let mask = u64::MAX >> (WORD_BITS - 1 - before % WORD_BITS);
        let word = self.words[block] & mask;
        if word != 0 {
            return Some(block * WORD_BITS + (WORD_BITS - 1 - word.leading_zeros() as usize));
        }
        self.words[..block]
            .iter()
            .rposition(|word| *word != 0)
            .map(|block| {
                block * WORD_BITS + (WORD_BITS - 1 - self.words[block].leading_zeros() as usize)
            })
    }

    fn next_from(&self, start: usize) -> Option<usize> {
        let block = start / WORD_BITS;
        let word = self.words.get(block)? & (u64::MAX << (start % WORD_BITS));
        if word != 0 {
            return Some(block * WORD_BITS + word.trailing_zeros() as usize);
        }
        let next = block + 1;
        self.words[next..]
            .iter()
            .position(|word| *word != 0)
            .map(|offset| next + offset)
            .map(|block| block * WORD_BITS + self.words[block].trailing_zeros() as usize)
    }
}
