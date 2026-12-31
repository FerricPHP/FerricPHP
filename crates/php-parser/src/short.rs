// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The bytes of a name: up to fifteen are kept in the place of the pointer
//! and the length a `Box<[u8]>` would take, so that most names of a script
//! are no allocation. The tree has one at every variable, property and call.

use std::fmt;
use std::ops::Deref;

/// How many bytes fit.
const FIT: usize = 15;

/// Where the bytes are: here, that many of them, or behind a pointer. (An
/// enum of few of a byte's values: the others tell the variants apart of an
/// enum that has a name in it, which then is no larger than the name.)
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[rustfmt::skip]
enum Kind {
    L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12, L13, L14, L15, Far,
}

/// `Kind` by length.
const LENGTHS: [Kind; FIT + 1] = {
    use Kind::*;
    [
        L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12, L13, L14, L15,
    ]
};

/// Bytes that do not change, in sixteen bytes.
#[repr(C, align(8))]
pub struct ShortBytes {
    /// The bytes, then zeros; or the address of a `Box<[u8]>`'s, and in seven
    /// bytes its length.
    bytes: [u8; FIT],
    kind: Kind,
}

const _: () = assert!(size_of::<ShortBytes>() == 16 && size_of::<Option<ShortBytes>>() == 16);
const _: () = assert!(size_of::<*mut u8>() <= 8);

impl ShortBytes {
    /// A copy of `s`.
    #[inline]
    #[must_use]
    pub fn new(s: &[u8]) -> Self {
        if s.len() > FIT {
            return Self::far(s.into());
        }
        let mut bytes = [0; FIT];
        // (A length the compiler knows is copied without a call.)
        if let (Some(a), Some(b)) = (s.first_chunk::<4>(), s.last_chunk::<4>()) {
            if let (Some(c), Some(d)) = (s.first_chunk::<8>(), s.last_chunk::<8>()) {
                bytes[..8].copy_from_slice(c);
                bytes[s.len() - 8..s.len()].copy_from_slice(d);
            } else {
                bytes[..4].copy_from_slice(a);
                bytes[s.len() - 4..s.len()].copy_from_slice(b);
            }
        } else {
            for (to, from) in bytes.iter_mut().zip(s) {
                *to = *from;
            }
        }
        ShortBytes {
            bytes,
            kind: LENGTHS[s.len()],
        }
    }

    #[cold]
    fn far(s: Box<[u8]>) -> Self {
        let len = s.len() as u64;
        debug_assert!(len >> 56 == 0);
        let at = Box::into_raw(s).cast::<u8>();
        let mut bytes = [0; FIT];
        bytes[..8].copy_from_slice(&(at.expose_provenance() as u64).to_le_bytes());
        bytes[8..].copy_from_slice(&len.to_le_bytes()[..7]);
        ShortBytes {
            bytes,
            kind: Kind::Far,
        }
    }

    /// The boxed bytes, when they are.
    #[inline]
    fn boxed(&self) -> Option<*mut [u8]> {
        if self.kind != Kind::Far {
            return None;
        }
        let (mut at, mut len) = ([0; 8], [0; 8]);
        at.copy_from_slice(&self.bytes[..8]);
        len[..7].copy_from_slice(&self.bytes[8..]);
        #[allow(clippy::cast_possible_truncation)] // they were `usize`s
        let (at, len) = (
            u64::from_le_bytes(at) as usize,
            u64::from_le_bytes(len) as usize,
        );
        let at = std::ptr::with_exposed_provenance_mut(at);
        Some(std::ptr::slice_from_raw_parts_mut(at, len))
    }
}

impl Drop for ShortBytes {
    #[inline]
    fn drop(&mut self) {
        if let Some(b) = self.boxed() {
            // SAFETY: the box taken apart in `far`, which is this value's.
            drop(unsafe { Box::from_raw(b) });
        }
    }
}

impl Deref for ShortBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        match self.boxed() {
            None => &self.bytes[..self.kind as usize],
            // SAFETY: the box is there as long as this value.
            Some(b) => unsafe { &*b },
        }
    }
}

impl Clone for ShortBytes {
    fn clone(&self) -> Self {
        Self::new(self)
    }
}

impl fmt::Debug for ShortBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl PartialEq for ShortBytes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for ShortBytes {}

impl From<&[u8]> for ShortBytes {
    #[inline]
    fn from(s: &[u8]) -> Self {
        Self::new(s)
    }
}

impl From<Vec<u8>> for ShortBytes {
    fn from(s: Vec<u8>) -> Self {
        if s.len() > FIT {
            Self::far(s.into())
        } else {
            Self::new(&s)
        }
    }
}

impl AsRef<[u8]> for ShortBytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_bytes_it_was_made_of() {
        let all: Vec<u8> = (1..=60).collect();
        for n in 0..=all.len() {
            let s = &all[..n];
            for short in [
                ShortBytes::new(s),
                s.to_vec().into(),
                ShortBytes::new(s).clone(),
            ] {
                assert_eq!(&*short, s);
                assert_eq!(short.boxed().is_some(), n > 15);
                assert_eq!(short, ShortBytes::new(s));
                assert_eq!(format!("{short:?}"), format!("{s:?}"));
            }
        }
        assert_ne!(ShortBytes::new(b"a"), ShortBytes::new(b"a\0"));
    }
}
