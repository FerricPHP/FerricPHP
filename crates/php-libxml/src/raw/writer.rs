// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `xmlTextWriter` over Rust output sinks — calls the in-tree pure-Rust
//! [`XmlTextWriter`] directly without C-ABI round-trips.

use std::cell::RefCell;
use std::io::Write;

use super::io::output_buffer_from_writer;
use super::{ensure_init, guard};
use crate::ffi;
use crate::libxml2::xml::writer::XmlTextWriter;

/// Truncates a PHP byte string at its first NUL byte, matching C-string
/// semantics.
fn until_nul(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(i) => &bytes[..i],
        None => bytes,
    }
}

/// An owned `XmlTextWriter`. Dropping it flushes and closes its output
/// (`xmlFreeTextWriter()`).
#[derive(Debug)]
pub struct TextWriter {
    inner: RefCell<XmlTextWriter>,
}

impl TextWriter {
    /// A writer whose output goes to `sink` (flushed when the writer is dropped).
    pub fn to_sink(sink: Box<dyn Write>) -> Option<Self> {
        ensure_init();
        let out = output_buffer_from_writer(sink, std::ptr::null_mut());
        if out.is_null() {
            return None;
        }
        if let Some(w) = XmlTextWriter::from_output(out.cast()) {
            Some(Self {
                inner: RefCell::new(w),
            })
        } else {
            // SAFETY: `out` is a fresh output buffer that was not adopted.
            unsafe { ffi::xmlOutputBufferClose(out) };
            guard::resume();
            None
        }
    }

    /// Opens a URI through the installed output factory (stream hooks or plain files).
    pub fn to_uri(uri: &[u8]) -> Option<Self> {
        ensure_init();
        let w = XmlTextWriter::from_filename(until_nul(uri), 0);
        guard::resume();
        w.map(|w| Self {
            inner: RefCell::new(w),
        })
    }

    fn call(&self, f: impl FnOnce(&mut XmlTextWriter) -> i32) -> i32 {
        let r = f(&mut self.inner.borrow_mut());
        guard::resume();
        r
    }

    /// `xmlTextWriterSetIndent`.
    pub fn set_indent(&self, indent: bool) -> i32 {
        self.call(|w| w.set_indent(indent))
    }

    /// `xmlTextWriterSetIndentString`.
    pub fn set_indent_string(&self, s: &[u8]) -> i32 {
        self.call(|w| w.set_indent_string(until_nul(s)))
    }

    /// `xmlTextWriterStartDocument(version, encoding, standalone)`.
    pub fn start_document(
        &self,
        version: Option<&[u8]>,
        encoding: Option<&[u8]>,
        standalone: Option<&[u8]>,
    ) -> i32 {
        self.call(|w| {
            w.start_document(
                version.map(until_nul),
                encoding.map(until_nul),
                standalone.map(until_nul),
            )
        })
    }

    /// One-string-argument operations.
    pub fn op1(&self, op: Op1, arg: &[u8]) -> i32 {
        let a = until_nul(arg);
        self.call(|w| match op {
            Op1::StartElement => w.start_element(a),
            Op1::StartAttribute => w.start_attribute(a),
            Op1::StartPi => w.start_pi(a),
            Op1::WriteCData => w.write_cdata(Some(a)),
            Op1::WriteRaw => w.write_raw_bytes(a),
            Op1::WriteString => w.write_string(a),
            Op1::WriteComment => w.write_comment(a),
            Op1::StartDtdElement => w.start_dtd_element(a),
            Op1::StartDtdAttlist => w.start_dtd_attlist(a),
        })
    }

    /// Two-string-argument operations.
    pub fn op2(&self, op: Op2, a: &[u8], b: &[u8]) -> i32 {
        let (a, b) = (until_nul(a), until_nul(b));
        self.call(|w| match op {
            Op2::WriteAttribute => w.write_attribute(a, b),
            Op2::WriteElement => w.write_element(a, Some(b)),
            Op2::WritePi => w.write_pi(a, Some(b)),
            Op2::WriteDtdElement => w.write_dtd_element(a, b),
            Op2::WriteDtdAttlist => w.write_dtd_attlist(a, b),
        })
    }

    /// Argument-less operations.
    pub fn op0(&self, op: Op0) -> i32 {
        self.call(|w| match op {
            Op0::EndDocument => w.end_document(),
            Op0::EndElement => w.end_element(),
            Op0::FullEndElement => w.full_end_element(),
            Op0::EndAttribute => w.end_attribute(),
            Op0::EndPi => w.end_pi(),
            Op0::StartCData => w.start_cdata(),
            Op0::EndCData => w.end_cdata(),
            Op0::StartComment => w.start_comment(),
            Op0::EndComment => w.end_comment(),
            Op0::EndDtd => w.end_dtd(),
            Op0::EndDtdElement => w.end_dtd_element(),
            Op0::EndDtdAttlist => w.end_dtd_attlist(),
            Op0::EndDtdEntity => w.end_dtd_entity(),
            Op0::Flush => w.flush(),
        })
    }

    /// `xmlTextWriterStartElementNS` / `StartAttributeNS`.
    pub fn start_ns(
        &self,
        attribute: bool,
        prefix: Option<&[u8]>,
        name: &[u8],
        uri: Option<&[u8]>,
    ) -> i32 {
        let (p, n, u) = (prefix.map(until_nul), until_nul(name), uri.map(until_nul));
        self.call(|w| {
            if attribute {
                w.start_attribute_ns(p, n, u)
            } else {
                w.start_element_ns(p, n, u)
            }
        })
    }

    /// `xmlTextWriterWriteElementNS` / `WriteAttributeNS`.
    pub fn write_ns(
        &self,
        attribute: bool,
        prefix: Option<&[u8]>,
        name: &[u8],
        uri: Option<&[u8]>,
        content: &[u8],
    ) -> i32 {
        let (p, n, u, c) = (
            prefix.map(until_nul),
            until_nul(name),
            uri.map(until_nul),
            until_nul(content),
        );
        self.call(|w| {
            if attribute {
                w.write_attribute_ns(p, n, u, c)
            } else {
                w.write_element_ns(p, n, u, Some(c))
            }
        })
    }

    /// `xmlTextWriterStartDTD`.
    pub fn start_dtd(&self, name: &[u8], pubid: Option<&[u8]>, sysid: Option<&[u8]>) -> i32 {
        self.call(|w| w.start_dtd(until_nul(name), pubid.map(until_nul), sysid.map(until_nul)))
    }

    /// `xmlTextWriterWriteDTD`.
    pub fn write_dtd(
        &self,
        name: &[u8],
        pubid: Option<&[u8]>,
        sysid: Option<&[u8]>,
        subset: Option<&[u8]>,
    ) -> i32 {
        self.call(|w| {
            w.write_dtd(
                until_nul(name),
                pubid.map(until_nul),
                sysid.map(until_nul),
                subset.map(until_nul),
            )
        })
    }

    /// `xmlTextWriterStartDTDEntity`.
    pub fn start_dtd_entity(&self, parameter: bool, name: &[u8]) -> i32 {
        self.call(|w| w.start_dtd_entity(parameter, until_nul(name)))
    }

    /// `xmlTextWriterWriteDTDEntity`.
    pub fn write_dtd_entity(&self, entity: &DtdEntity<'_>) -> i32 {
        self.call(|w| {
            w.write_dtd_entity(
                entity.parameter,
                until_nul(entity.name),
                entity.public_id.map(until_nul),
                entity.system_id.map(until_nul),
                entity.ndata.map(until_nul),
                Some(until_nul(entity.content)),
            )
        })
    }
}

impl Drop for TextWriter {
    fn drop(&mut self) {
        self.inner.borrow_mut().close();
        guard::resume();
    }
}

/// Arguments of `xmlTextWriterWriteDTDEntity`.
#[derive(Debug, Clone, Copy)]
pub struct DtdEntity<'a> {
    /// Parameter entity (`%name;`).
    pub parameter: bool,
    /// Entity name.
    pub name: &'a [u8],
    /// Public identifier.
    pub public_id: Option<&'a [u8]>,
    /// System identifier.
    pub system_id: Option<&'a [u8]>,
    /// NDATA notation.
    pub ndata: Option<&'a [u8]>,
    /// Replacement text.
    pub content: &'a [u8],
}

/// One-argument writer operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op1 {
    /// `xmlTextWriterStartElement`.
    StartElement,
    /// `xmlTextWriterStartAttribute`.
    StartAttribute,
    /// `xmlTextWriterStartPI`.
    StartPi,
    /// `xmlTextWriterWriteCDATA`.
    WriteCData,
    /// `xmlTextWriterWriteRaw`.
    WriteRaw,
    /// `xmlTextWriterWriteString`.
    WriteString,
    /// `xmlTextWriterWriteComment`.
    WriteComment,
    /// `xmlTextWriterStartDTDElement`.
    StartDtdElement,
    /// `xmlTextWriterStartDTDAttlist`.
    StartDtdAttlist,
}

/// Two-argument writer operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op2 {
    /// `xmlTextWriterWriteAttribute`.
    WriteAttribute,
    /// `xmlTextWriterWriteElement`.
    WriteElement,
    /// `xmlTextWriterWritePI`.
    WritePi,
    /// `xmlTextWriterWriteDTDElement`.
    WriteDtdElement,
    /// `xmlTextWriterWriteDTDAttlist`.
    WriteDtdAttlist,
}

/// Argument-less writer operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op0 {
    /// `xmlTextWriterEndDocument`.
    EndDocument,
    /// `xmlTextWriterEndElement`.
    EndElement,
    /// `xmlTextWriterFullEndElement`.
    FullEndElement,
    /// `xmlTextWriterEndAttribute`.
    EndAttribute,
    /// `xmlTextWriterEndPI`.
    EndPi,
    /// `xmlTextWriterStartCDATA`.
    StartCData,
    /// `xmlTextWriterEndCDATA`.
    EndCData,
    /// `xmlTextWriterStartComment`.
    StartComment,
    /// `xmlTextWriterEndComment`.
    EndComment,
    /// `xmlTextWriterEndDTD`.
    EndDtd,
    /// `xmlTextWriterEndDTDElement`.
    EndDtdElement,
    /// `xmlTextWriterEndDTDAttlist`.
    EndDtdAttlist,
    /// `xmlTextWriterEndDTDEntity`.
    EndDtdEntity,
    /// `xmlTextWriterFlush`.
    Flush,
}
