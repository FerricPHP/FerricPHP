// Derived from OpenSSL 3.0.13 crypto/x509/x509name.c and the encoder of
// crypto/x509/x_name.c (x509_name_encode).
//   Copyright 1995-2022 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Names being built: `X509_NAME_add_entry` with its `loc` and `set`
//! rules, `X509_NAME_delete_entry`, the `_by_txt` and `_by_NID` adders,
//! and the DER encoding, each RDN's SET OF sorted.

use super::mbstr::{self, AsnStr, Inform};
use crate::obj;
use crate::pk::err::{lib, raise};

/// `X509_R_INVALID_FIELD_NAME`.
const X509_R_INVALID_FIELD_NAME: u32 = 119;
/// `X509_R_UNKNOWN_NID`.
const X509_R_UNKNOWN_NID: u32 = 109;

/// One `X509_NAME_ENTRY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    /// The attribute type's OID contents.
    pub oid: Vec<u8>,
    /// The RDN it belongs to.
    pub set: i32,
    /// The value.
    pub value: AsnStr,
}

/// An `X509_NAME` under construction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameBuilder {
    /// The entries in order.
    pub entries: Vec<NameEntry>,
}

impl NameBuilder {
    /// An empty name.
    pub fn new() -> Self {
        Self::default()
    }

    /// The entries of a decoded name, in order.
    pub fn from_name(n: &super::Name) -> Self {
        Self {
            entries: n
                .entries
                .iter()
                .map(|e| NameEntry {
                    oid: e.oid.clone(),
                    set: i32::try_from(e.set).unwrap_or(i32::MAX),
                    value: AsnStr {
                        tag: e.kind,
                        data: e.value.clone(),
                    },
                })
                .collect(),
        }
    }

    /// `X509_NAME_entry_count`.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// `X509_NAME_add_entry(name, ne, loc, set)`.
    pub fn add_entry(&mut self, oid: Vec<u8>, value: AsnStr, loc: i32, set: i32) {
        let n = self.entries.len();
        let loc = usize::try_from(loc).map_or(n, |l| l.min(n));
        let mut inc = set == 0;
        let set = if set == -1 {
            if loc == 0 {
                inc = true;
                0
            } else {
                self.entries[loc - 1].set
            }
        } else if loc >= n {
            if loc == 0 {
                0
            } else {
                self.entries[loc - 1].set + 1
            }
        } else {
            self.entries[loc].set
        };
        self.entries.insert(loc, NameEntry { oid, set, value });
        if inc {
            for e in &mut self.entries[loc + 1..] {
                e.set += 1;
            }
        }
    }

    /// `X509_NAME_delete_entry`.
    pub fn delete_entry(&mut self, loc: usize) -> Option<NameEntry> {
        if loc >= self.entries.len() {
            return None;
        }
        let ret = self.entries.remove(loc);
        let n = self.entries.len();
        if loc == n {
            return Some(ret);
        }
        let set_prev = if loc == 0 {
            ret.set - 1
        } else {
            self.entries[loc - 1].set
        };
        let set_next = self.entries[loc].set;
        if set_prev + 1 < set_next {
            for e in &mut self.entries[loc..] {
                e.set -= 1;
            }
        }
        Some(ret)
    }

    /// `X509_NAME_get_index_by_OBJ`.
    pub fn index_by_obj(&self, oid: &[u8], lastpos: i32) -> i32 {
        let start = usize::try_from(lastpos.max(-1) + 1).unwrap_or(0);
        self.entries
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, e)| e.oid == oid)
            .map_or(-1, |(i, _)| i32::try_from(i).unwrap_or(-1))
    }

    /// `X509_NAME_get_index_by_NID`: -2 (and `OBJ_R_UNKNOWN_NID`) for a NID
    /// with no object.
    pub fn index_by_nid(&self, nid: i32, lastpos: i32) -> i32 {
        match obj::nid2obj(nid) {
            Some(oid) => self.index_by_obj(&oid, lastpos),
            None => -2,
        }
    }

    /// `X509_NAME_add_entry_by_txt(name, field, MBSTRING_*, bytes, len,
    /// loc, set)`.
    pub fn add_entry_by_txt(
        &mut self,
        field: &[u8],
        inform: Inform,
        bytes: &[u8],
        loc: i32,
        set: i32,
    ) -> bool {
        let Some(oid) = obj::txt2obj(field, false) else {
            raise(lib::X509, X509_R_INVALID_FIELD_NAME);
            return false;
        };
        self.add_entry_by_obj(oid, inform, bytes, loc, set)
    }

    /// `X509_NAME_add_entry_by_NID`.
    pub fn add_entry_by_nid(
        &mut self,
        nid: i32,
        inform: Inform,
        bytes: &[u8],
        loc: i32,
        set: i32,
    ) -> bool {
        let Some(oid) = obj::nid2obj(nid) else {
            raise(lib::X509, X509_R_UNKNOWN_NID);
            return false;
        };
        self.add_entry_by_obj(oid, inform, bytes, loc, set)
    }

    /// `X509_NAME_add_entry_by_OBJ`: the value typed by
    /// `ASN1_STRING_set_by_NID` for the object's NID.
    fn add_entry_by_obj(
        &mut self,
        oid: Vec<u8>,
        inform: Inform,
        bytes: &[u8],
        loc: i32,
        set: i32,
    ) -> bool {
        let Some(value) = mbstr::set_by_nid(bytes, inform, obj::obj2nid(&oid)) else {
            return false;
        };
        self.add_entry(oid, value, loc, set);
        true
    }

    /// Whether every entry has an OID: `i2d_X509_NAME` fails on an object
    /// made from a name with none.
    pub fn encodable(&self) -> bool {
        self.entries.iter().all(|e| !e.oid.is_empty())
    }

    /// `i2d_X509_NAME`: a SEQUENCE of one SET per run of equal `set`
    /// values, each SET OF sorted by its members' encodings.
    pub fn to_der(&self) -> Vec<u8> {
        let mut rdns = Vec::new();
        let mut i = 0;
        while i < self.entries.len() {
            let set = self.entries[i].set;
            let mut members: Vec<Vec<u8>> = Vec::new();
            while i < self.entries.len() && self.entries[i].set == set {
                let e = &self.entries[i];
                let mut v = super::tlv(0x06, &e.oid);
                v.extend_from_slice(&super::tlv(e.value.tag, &e.value.data));
                members.push(super::tlv(0x30, &v));
                i += 1;
            }
            members.sort_by(|a, b| super::der_cmp(a, b));
            rdns.extend_from_slice(&super::tlv(0x31, &members.concat()));
        }
        super::tlv(0x30, &rdns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    type Op<'a> = (&'a [u8], &'a [u8], i32, i32);

    fn drain() -> Vec<u64> {
        std::iter::from_fn(|| Some(crate::pk::err::get_error()).filter(|&e| e != 0)).collect()
    }

    /// Entries added at every `loc` and `set`, and deleted, give the
    /// encoding and errors libcrypto gives.
    #[test]
    fn builds_as_libcrypto() {
        ffi::init();
        let cases: &[&[Op<'_>]] = &[
            &[
                (b"CN", b"a", -1, 0),
                (b"O", b"b", -1, 0),
                (b"C", b"AU", -1, 0),
            ],
            &[
                (b"CN", b"a", -1, 0),
                (b"O", b"b", -1, -1),
                (b"OU", b"c", -1, -1),
            ],
            &[
                (b"CN", b"zz", -1, 0),
                (b"CN", b"aa", -1, -1),
                (b"O", b"m", 0, 0),
            ],
            &[
                (b"CN", b"a", 0, -1),
                (b"O", b"b", 0, -1),
                (b"L", b"c", 1, 0),
            ],
            &[(b"CN", b"a", 5, 1), (b"O", b"b", 0, 2), (b"L", b"c", 1, 1)],
            &[
                (b"2.5.4.3", b"x", -1, 0),
                (b"1.2.3.4", b"caf\xc3\xa9", -1, 0),
            ],
            &[(b"C", b"AUS", -1, 0)],
            &[(b"nope", b"x", -1, 0)],
            &[(b"emailAddress", b"\xc3\xa9", -1, 0)],
            &[(b"CN", b"", -1, 0)],
            &[(b"x", b"1", -1, 0)],
        ];
        for case in cases {
            for inform in [Inform::Utf8, Inform::Asc] {
                let mut ours = NameBuilder::new();
                let mut oks = Vec::new();
                for &(f, v, loc, set) in *case {
                    oks.push(ours.add_entry_by_txt(f, inform, v, loc, set));
                }
                let ours_e = drain();
                let theirs = ffi::name_build(case, inform == Inform::Utf8);
                let theirs_e = drain();
                assert_eq!(
                    (oks, ours.to_der(), ours_e),
                    (theirs.0, theirs.1, theirs_e),
                    "{case:?} {inform:?}"
                );
                for del in 0..=ours.entry_count() {
                    let mut o = ours.clone();
                    o.delete_entry(del);
                    assert_eq!(
                        o.to_der(),
                        ffi::name_build_delete(case, inform == Inform::Utf8, del),
                        "{case:?} delete {del}"
                    );
                    drain();
                }
            }
        }
        let n = NameBuilder::new();
        assert_eq!(n.index_by_nid(0, -1), -1);
        // A retired NID: no object.
        let retired = (1..obj::num_nid())
            .find(|&i| obj::nid2sn(i).is_none())
            .unwrap_or(0);
        assert_eq!(n.index_by_nid(retired, -1), -2);
        assert_eq!(drain(), vec![0x0400_0065]);
    }
}
