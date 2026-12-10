//! An EWAH bitmap as git reads it from a file (`ewah_read_mmap`,
//! `ewah_each_bit`).

pub(super) struct Ewah {
    /// How many bits the bitmap says it has.
    pub bit_size: u32,
    /// How many bytes it took.
    pub len: usize,
    words: Vec<u64>,
}

/// The bitmap at the start of `bytes`: its bit size, the number of words
/// and the words, and where the run-length word is.
pub(super) fn read(bytes: &[u8]) -> Option<Ewah> {
    let bit_size = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
    let count = usize::try_from(u32::from_be_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
    let end = 8usize.checked_add(count.checked_mul(8)?)?;
    let words = bytes
        .get(8..end)?
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&word| u64::from_be_bytes(word))
        .collect();
    // Four bytes more: where the last run-length word is.
    bytes.get(end..end + 4)?;
    Some(Ewah {
        bit_size,
        len: end + 4,
        words,
    })
}

impl Ewah {
    /// How many bits are set, if the words are in order and all the bits
    /// set are below `limit`.
    pub(super) fn ones(&self, limit: u64) -> Option<u64> {
        let mut at = 0;
        let mut position = 0u64;
        let mut ones = 0u64;
        while at < self.words.len() {
            let word = self.words[at];
            let run = (word >> 1) & 0xffff_ffff;
            let literals = usize::try_from(word >> 33).ok()?;
            at += 1;
            let bits = run * 64;
            if word & 1 == 1 {
                ones += bits;
                position += bits;
                if position > limit {
                    return None;
                }
            } else {
                position += bits;
            }
            for literal in self.words.get(at..at.checked_add(literals)?)? {
                if *literal != 0 && position + 64 - u64::from(literal.leading_zeros()) > limit {
                    return None;
                }
                ones += u64::from(literal.count_ones());
                position += 64;
            }
            at += literals;
        }
        Some(ones)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(bits: u32, words: &[u64]) -> Vec<u8> {
        let mut bytes = bits.to_be_bytes().to_vec();
        bytes.extend(u32::try_from(words.len()).unwrap().to_be_bytes());
        for word in words {
            bytes.extend(word.to_be_bytes());
        }
        bytes.extend(0u32.to_be_bytes());
        bytes
    }

    #[test]
    fn a_bitmap_is_counted_as_git_walks_it() {
        // One literal word after a run of no bits, with bits 0 and 2 set.
        let word = 1u64 << 33;
        let read = read(&bitmap(3, &[word, 0b101])).unwrap();
        assert_eq!(read.len, 8 + 16 + 4);
        assert_eq!(read.ones(3), Some(2));
        assert_eq!(read.ones(2), None);
        // A run of one bits: two words of them.
        let run = (2u64 << 1) | 1;
        assert_eq!(
            super::read(&bitmap(128, &[run])).unwrap().ones(128),
            Some(128)
        );
        assert_eq!(super::read(&bitmap(128, &[run])).unwrap().ones(127), None);
        // More literal words than there are.
        assert_eq!(super::read(&bitmap(0, &[word])).unwrap().ones(64), None);
        assert!(super::read(&bitmap(0, &[word, 1])[..27]).is_none());
        assert!(super::read(b"").is_none());
    }
}
