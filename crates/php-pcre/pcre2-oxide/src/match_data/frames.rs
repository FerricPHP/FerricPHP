//! The buffer of the backtracking frames of a block of results,
//! `match_data->heapframes` of the original.
//!
//! The frames of a match lie in one buffer of words, which the block of
//! results asks its memory functions for and keeps for the next match. The
//! requests are those of pcre2_match.c, so that a caller with memory
//! functions of its own sees the sizes and the order of the original.

use crate::memory::Block;

/// The size of a word in bytes.
pub const WORD_BYTES: usize = 8;
/// The size of a `uint32_t` of a pair in a word.
const HALF_BYTES: usize = WORD_BYTES / 2;

/// A word of a frame, eight bytes that are aligned as a pointer of the
/// original. It has a position or a size, a pair of `uint32_t` in the
/// order of their addresses, or single bytes. Each of them is read and
/// written on its own, as a field of `heapframe` is in the original.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C, align(8))]
pub struct Word([u8; WORD_BYTES]);

impl Word {
    /// A word with every bit set, `PCRE2_UNSET` as a whole word.
    pub const UNSET: Word = Word([0xff; WORD_BYTES]);

    /// The word as a position or a size.
    #[inline(always)]
    pub fn whole(&self) -> usize {
        u64::from_ne_bytes(self.0) as usize
    }

    /// Sets the word to a position or a size.
    #[inline(always)]
    pub fn set_whole(&mut self, value: usize) {
        self.0 = (value as u64).to_ne_bytes();
    }

    /// The first `uint32_t` of a pair.
    #[inline(always)]
    pub fn low(&self) -> u32 {
        let (low, _) = self.halves();
        u32::from_ne_bytes(*low)
    }

    /// Sets the low half of the word.
    #[inline(always)]
    pub fn set_low(&mut self, value: u32) {
        self.0[..HALF_BYTES].copy_from_slice(&value.to_ne_bytes());
    }

    /// The second `uint32_t` of a pair.
    #[inline(always)]
    pub fn high(&self) -> u32 {
        let (_, high) = self.halves();
        u32::from_ne_bytes(*high)
    }

    /// Sets the high half of the word.
    #[inline(always)]
    pub fn set_high(&mut self, value: u32) {
        self.0[HALF_BYTES..].copy_from_slice(&value.to_ne_bytes());
    }

    /// The two halves of the word. Their sizes are known when the code is
    /// compiled, so a half is read with one instruction.
    #[inline(always)]
    fn halves(&self) -> (&[u8; HALF_BYTES], &[u8; HALF_BYTES]) {
        let (low, high) = self.0.split_at(HALF_BYTES);
        match (low.try_into(), high.try_into()) {
            (Ok(low), Ok(high)) => (low, high),
            _ => (&[0; HALF_BYTES], &[0; HALF_BYTES]),
        }
    }

    /// One of the first four bytes.
    #[inline(always)]
    pub fn byte<const N: usize>(&self) -> u8 {
        self.0[N]
    }

    /// Sets byte `N` of the word.
    #[inline(always)]
    pub fn set_byte<const N: usize>(&mut self, value: u8) {
        self.0[N] = value;
    }
}

/// The buffer of frames of a block of results. A match takes the buffer
/// out of the block while it runs and puts it back at its end, so that the
/// engine reaches the frames without a look at the block.
pub trait Frames {
    /// The buffer, one block of the memory functions.
    type Buffer: Block<Word>;

    /// The size of the buffer in bytes, `heapframes_size`, or zero when
    /// the block has none.
    fn size(&self) -> usize;

    /// Asks the memory functions of the block for a buffer of `bytes`
    /// bytes.
    fn request(&self, bytes: usize) -> Option<Self::Buffer>;

    /// Gives the buffer back, or calls the function that frees memory
    /// with null when there is none, and asks for one of `bytes` bytes,
    /// `pcre2_match()`. False when the request fails, which
    /// leaves the block without a buffer.
    fn renew(&mut self, bytes: usize) -> bool {
        self.clear();
        match self.request(bytes) {
            Some(buffer) => {
                self.put(buffer, bytes);
                true
            }
            None => false,
        }
    }

    /// Hands the buffer out for a match. The block has none until `put()`.
    fn take(&mut self) -> Option<Self::Buffer>;

    /// Takes the buffer back after a match, with its size in bytes.
    fn put(&mut self, buffer: Self::Buffer, bytes: usize);

    /// Asks for a buffer of `bytes` bytes, copies the first `used` words
    /// of `buffer` into it and gives the old one back,
    /// `match()`. False when the request fails, which leaves `buffer` as it
    /// is.
    fn grow(&self, buffer: &mut Self::Buffer, bytes: usize, used: usize) -> bool {
        let Some(mut larger) = self.request(bytes) else {
            return false;
        };
        let ready = buffer.ready();
        larger.extend_from(ready.get(..used).unwrap_or(ready));
        // The old buffer goes back after the new one is there.
        drop(std::mem::replace(buffer, larger));
        self.grown(bytes);
        true
    }

    /// Notes the size of a buffer that grew while a match has it, for a
    /// block that a callout can read meanwhile.
    fn grown(&self, _bytes: usize) {}

    /// Gives the buffer back, or calls the function that frees memory
    /// with null, as `CLEAR_HEAP_FRAMES` of the test driver of the
    /// original does.
    fn clear(&mut self);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_has_its_parts_at_the_addresses_of_the_original() {
        let mut word = Word::default();
        let value = 0x1122_3344_5566_7788_u64 as usize;
        word.set_whole(value);
        assert_eq!(word.whole(), value);
        // A pair of `uint32_t` lies in the order of the addresses.
        let halves = |word: &Word| {
            let (low, high) = word.0.split_at(4);
            (
                u32::from_ne_bytes(low.try_into().unwrap()),
                u32::from_ne_bytes(high.try_into().unwrap()),
            )
        };
        assert_eq!((word.low(), word.high()), halves(&word));

        // The halves and the bytes do not disturb each other.
        word.set_low(1);
        word.set_high(u32::MAX);
        assert_eq!((word.low(), word.high()), (1, u32::MAX));
        word.set_low(u32::MAX);
        word.set_high(2);
        assert_eq!((word.low(), word.high()), (u32::MAX, 2));
        word.set_low(0);
        word.set_byte::<0>(9);
        word.set_byte::<1>(8);
        word.set_byte::<2>(7);
        word.set_byte::<3>(6);
        word.set_byte::<1>(5);
        assert_eq!(
            [
                word.byte::<0>(),
                word.byte::<1>(),
                word.byte::<2>(),
                word.byte::<3>()
            ],
            [9, 5, 7, 6]
        );
        assert_eq!(word.low(), u32::from_ne_bytes([9, 5, 7, 6]));
        assert_eq!(word.high(), 2);

        assert_eq!(Word::UNSET.whole(), usize::MAX);
        assert_eq!((size_of::<Word>(), align_of::<Word>()), (8, 8));
    }
}
