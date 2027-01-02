// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! One look at the text of a statement, before what costs a pass of its own: most
//! statements have nothing in them that needs one.

/// What is looked for, without regard to case and to quotes.
const SOUGHT: [&[u8]; 11] = [
    b"collate",
    b"pragma_",
    b"match",
    b"regexp",
    b"--",
    b"/*",
    b"\x01",
    b";",
    b"distinct",
    b"lateral",
    b"within",
];
const COLLATE: u64 = last_of(0);
const PRAGMA: u64 = last_of(1);
const OPERATOR: u64 = last_of(2) | last_of(3);
const COMMENT: u64 = last_of(4) | last_of(5);
const MARK: u64 = last_of(6);
const SEMICOLON: u64 = last_of(7);
const EXTENSION: u64 = last_of(8) | last_of(9) | last_of(10);

/// The bit for the last byte of the word `n` of [`SOUGHT`]: each byte of all of
/// them has one, in their order.
const fn last_of(n: usize) -> u64 {
    let (mut i, mut end) = (0, 0);
    while i <= n {
        end += SOUGHT[i].len();
        i += 1;
    }
    1 << (end - 1)
}

/// The bits of the first bytes of the words.
const FIRST: u64 = {
    let (mut n, mut first) = (1, 1);
    while n < SOUGHT.len() {
        first |= last_of(n - 1) << 1;
        n += 1;
    }
    first
};

/// For each byte, the bits of the places it has in the words.
const PLACES: [u64; 256] = {
    let mut places = [0; 256];
    let (mut n, mut bit) = (0, 0);
    while n < SOUGHT.len() {
        let mut i = 0;
        while i < SOUGHT[n].len() {
            let b = SOUGHT[n][i];
            places[b as usize] |= 1 << bit;
            if b.is_ascii_lowercase() {
                places[b.to_ascii_uppercase() as usize] |= 1 << bit;
            }
            bit += 1;
            i += 1;
        }
        n += 1;
    }
    places
};

/// What the text of a statement may have in it. (A word in quotes counts too.)
#[derive(Clone, Copy)]
pub(crate) struct Look(u64);

impl Look {
    /// A look at `sql` up to its first `;`. When another statement may follow
    /// that, everything may be there.
    pub fn at(sql: &[u8]) -> Self {
        // Bit `i` of `state`: the bytes read last are a word up to its byte `i`.
        let (mut state, mut found) = (0, 0);
        for (i, &b) in sql.iter().enumerate() {
            state = (state << 1 | FIRST) & PLACES[usize::from(b)];
            found |= state;
            if b == b';' {
                let ends = sql[i + 1..].iter().all(u8::is_ascii_whitespace);
                return Look(if ends { found } else { u64::MAX });
            }
        }
        Look(found)
    }

    /// Whether the word `COLLATE` may be there.
    pub fn collate(self) -> bool {
        self.0 & COLLATE != 0
    }

    /// Whether `MATCH` or `REGEXP` may be.
    pub fn operator(self) -> bool {
        self.0 & OPERATOR != 0
    }

    /// Whether a function named `pragma_..` may be.
    pub fn pragma(self) -> bool {
        self.0 & PRAGMA != 0
    }

    /// Whether a word may be that begins what the engine has in a query and `SQLite` hasn't.
    pub fn extension(self) -> bool {
        self.0 & EXTENSION != 0
    }

    /// Whether one of our own marks may be.
    pub fn mark(self) -> bool {
        self.0 & MARK != 0
    }

    /// Whether the text is one statement up to its end, without `;` and comment.
    pub fn is_one(self) -> bool {
        self.0 & (SEMICOLON | COMMENT) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_seen_wherever_they_stand() {
        let seen = |sql: &str| {
            let look = Look::at(sql.as_bytes());
            let all = [
                (look.collate(), 'c'),
                (look.pragma(), 'p'),
                (look.operator(), 'o'),
                (look.mark(), 'm'),
                (!look.is_one(), ';'),
            ];
            all.iter().filter(|a| a.0).map(|a| a.1).collect::<String>()
        };
        for (sql, want) in [
            ("", ""),
            ("select * from \"users\" where \"id\" = ? limit 1", ""),
            ("select a from t order by a CoLLate nocase", "c"),
            ("select 'collate'", "c"),
            ("select a colcollate", "c"),
            ("select a c, ollate from t", ""),
            ("select * from PRAGMA_table_info('t')", "p"),
            ("pragma table_info(t)", ""),
            ("select a mmatch b", "o"),
            ("select a regregexp b", "o"),
            ("select a rexexp b", ""),
            ("select 1 - -1, 2 / * 3", ""),
            ("select 1 -- one", ";"),
            ("select 1 /* one */", ";"),
            ("select 1\n/*\u{1}in order*/", "m;"),
            ("select 1; \n", ";"),
            ("select 1; select 2", "cpom;"),
            ("select ';'", "cpom;"),
        ] {
            assert_eq!(seen(sql), want, "{sql}");
        }
    }
}
