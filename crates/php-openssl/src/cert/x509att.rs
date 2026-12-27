// Derived from OpenSSL 3.0.13 crypto/x509/x509_att.c, crypto/x509/x509_req.c
// and crypto/x509/x_req.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The attributes of a request being built (`X509_REQ_add1_attr_by_NID`,
//! `X509_REQ_add1_attr_by_txt`, `X509_REQ_add_extensions`) and the
//! `CertificationRequestInfo` they go into.

use super::mbstr::{self, Inform};
use crate::obj;
use crate::pk::err::{self, lib, raise};

/// `X509_R_UNKNOWN_NID`.
const UNKNOWN_NID: u32 = 109;
/// `X509_R_INVALID_FIELD_NAME`.
const INVALID_FIELD_NAME: u32 = 119;
/// `X509_R_DUPLICATE_ATTRIBUTE`.
const DUPLICATE_ATTRIBUTE: u32 = 140;

/// `NID_ext_req`.
pub const NID_EXT_REQ: i32 = 172;

/// One `X509_ATTRIBUTE`: its type and the encoding of each value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub oid: Vec<u8>,
    pub values: Vec<Vec<u8>>,
}

impl Attr {
    /// `SEQUENCE { type, SET OF values }`, the values sorted.
    pub fn to_der(&self) -> Vec<u8> {
        let mut vals = self.values.clone();
        vals.sort_by(|a, b| super::der_cmp(a, b));
        let mut body = super::tlv(0x06, &self.oid);
        body.extend_from_slice(&super::tlv(0x31, &vals.concat()));
        super::tlv(0x30, &body)
    }
}

/// The attributes of an `X509_REQ`, in the order they were added. A
/// request has its (empty) stack from the start, so every addition makes
/// the duplicate check.
#[derive(Debug, Clone, Default)]
pub struct Attrs {
    pub list: Vec<Attr>,
}

/// `X509_ATTRIBUTE_set1_data(attr, MBSTRING_*, bytes, len)`: the value
/// as `ASN1_STRING_set_by_NID` makes it.
fn string_value(oid: &[u8], inform: Inform, bytes: &[u8]) -> Option<Vec<u8>> {
    let Some(s) = mbstr::set_by_nid(bytes, inform, obj::obj2nid(oid)) else {
        raise(lib::X509, err::R_ASN1_LIB);
        return None;
    };
    Some(super::tlv(s.tag, &s.data))
}

impl Attrs {
    /// `X509at_get_attr_by_OBJ(sk, obj, -1)`: `OBJ_cmp` compares lengths
    /// and contents.
    pub fn index_by_obj(&self, oid: &[u8]) -> i32 {
        self.list
            .iter()
            .position(|a| a.oid == oid)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1)
    }

    /// `X509_REQ_get_attr_by_NID(req, nid, -1)`: -2 for a NID with no
    /// object.
    pub fn index_by_nid(&self, nid: i32) -> i32 {
        match obj::nid2obj(nid) {
            Some(oid) => self.index_by_obj(&oid),
            None => -2,
        }
    }

    /// `X509_REQ_add1_attr_by_NID(req, nid, MBSTRING_*, bytes, len)`.
    pub fn add1_by_nid(&mut self, nid: i32, inform: Inform, bytes: &[u8]) -> bool {
        if self.index_by_nid(nid) != -1 {
            raise(lib::X509, DUPLICATE_ATTRIBUTE);
            return false;
        }
        let Some(oid) = obj::nid2obj(nid) else {
            raise(lib::X509, UNKNOWN_NID);
            return false;
        };
        let Some(value) = string_value(&oid, inform, bytes) else {
            return false;
        };
        self.list.push(Attr {
            oid,
            values: vec![value],
        });
        true
    }

    /// `X509_REQ_add1_attr_by_txt(req, name, MBSTRING_*, bytes, len)`.
    pub fn add1_by_txt(&mut self, name: &[u8], inform: Inform, bytes: &[u8]) -> bool {
        let Some(oid) = obj::txt2obj(name, false) else {
            raise(lib::X509, INVALID_FIELD_NAME);
            return false;
        };
        let Some(value) = string_value(&oid, inform, bytes) else {
            return false;
        };
        if self.index_by_obj(&oid) != -1 {
            raise(lib::X509, DUPLICATE_ATTRIBUTE);
            return false;
        }
        self.list.push(Attr {
            oid,
            values: vec![value],
        });
        true
    }

    /// `X509_REQ_add_extensions(req, exts)`: an `extensionRequest` whose
    /// value is the extensions' encoding (a `V_ASN1_SEQUENCE` type keeps
    /// it whole).
    pub fn add_extensions(&mut self, exts_der: &[u8]) -> bool {
        if self.index_by_nid(NID_EXT_REQ) != -1 {
            raise(lib::X509, DUPLICATE_ATTRIBUTE);
            return false;
        }
        let Some(oid) = obj::nid2obj(NID_EXT_REQ) else {
            raise(lib::X509, UNKNOWN_NID);
            return false;
        };
        self.list.push(Attr {
            oid,
            values: vec![exts_der.to_vec()],
        });
        true
    }

    /// Whether every attribute has an OID: an object made from a name
    /// with none does not encode.
    pub fn encodable(&self) -> bool {
        self.list.iter().all(|a| !a.oid.is_empty())
    }

    /// The `[0] IMPLICIT SET OF Attribute` of a request, sorted as DER
    /// sorts a SET OF.
    pub fn to_der(&self) -> Vec<u8> {
        let mut members: Vec<Vec<u8>> = self.list.iter().map(Attr::to_der).collect();
        members.sort_by(|a, b| super::der_cmp(a, b));
        super::tlv(0xA0, &members.concat())
    }
}

/// `X509_REQ_INFO` of a version 1 request: `{ 0, subject, key,
/// attributes }`.
pub fn req_info_der(subject: &[u8], spki: &[u8], attrs: &Attrs) -> Vec<u8> {
    let mut body = vec![0x02, 0x01, 0x00];
    body.extend_from_slice(subject);
    body.extend_from_slice(spki);
    body.extend_from_slice(&attrs.to_der());
    super::tlv(0x30, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    fn drain() -> Vec<u64> {
        std::iter::from_fn(|| Some(err::get_error()).filter(|&e| e != 0)).collect()
    }

    /// Attributes added by NID, by name and as extensions, good and bad,
    /// give libcrypto's encoding and errors.
    #[test]
    fn adds_as_libcrypto() {
        ffi::init();
        // (by NID?, name or NID, value)
        let cases: &[&[(bool, &str, &[u8])]] = &[
            &[(true, "54", b"secret")],
            &[(true, "54", b"")],
            &[(true, "54", b"\xff")],
            &[(true, "54", &[b'x'; 256])],
            &[(true, "54", b"caf\xc3\xa9")],
            &[(true, "49", b"name"), (true, "54", b"pw")],
            &[(true, "54", b"pw"), (true, "54", b"pw2")],
            &[(true, "13", b"x"), (true, "3", b"y")],
            &[(true, "48", b"a@b"), (true, "48", b"")],
            &[(false, "challengePassword", b"pw")],
            &[
                (false, "unstructuredName", b"n"),
                (false, "challengePassword", b"p"),
            ],
            &[
                (false, "challengePassword", b"p"),
                (false, "challengePassword", b"q"),
            ],
            &[(false, "challengePassword", b"")],
            &[(false, "nonsense", b"p")],
            &[(false, "1.2.3.4", b"p"), (false, "1.2.3.4", b"q")],
            &[(false, "1.2.3.4", b"p\xc3")],
            &[(false, "1.", b"p")],
            &[(false, "emailAddress", b"\xc3\xa9")],
            &[(true, "172", b"x"), (false, "extReq", b"y")],
        ];
        for case in cases {
            let req = ffi::X509Req::new().unwrap_or_else(|| panic!("req"));
            let mut ours = Attrs::default();
            drain();
            let mut oks = Vec::new();
            let mut our_errs = Vec::new();
            for &(by_nid, name, value) in *case {
                oks.push(if by_nid {
                    ours.add1_by_nid(name.parse().unwrap_or(0), Inform::Utf8, value)
                } else {
                    ours.add1_by_txt(name.as_bytes(), Inform::Utf8, value)
                });
            }
            our_errs.extend(drain());
            let mut theirs = Vec::new();
            for &(by_nid, name, value) in *case {
                theirs.push(if by_nid {
                    req.add_attr_by_nid(name.parse().unwrap_or(0), value)
                } else {
                    req.add_attr_by_txt(name.as_bytes(), value)
                });
            }
            let their_errs = drain();
            let ours_der: Vec<Vec<u8>> = ours.list.iter().map(Attr::to_der).collect();
            assert_eq!(
                (oks, our_errs, ours_der),
                (theirs, their_errs, req.attributes_der()),
                "{case:?}"
            );
        }
    }
}
