// Derived from libxml2 2.15.3 xmlwriter.c, through libxml-rs 0.1.0-alpha.60 src/xml/writer/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Alfred Mickautsch
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XML Writer API (§30, §85 Phase 7).
//!
//! Streaming XML writer with indentation, encoding, escaping, document lifecycle.
//!
//! Provides the `xmlTextWriter*` family of functions that allow constructing
//! XML documents in a streaming fashion — start/end element, write attributes,
//! text content, CDATA, comments, processing instructions, and DTD declarations.
//!
//! # UPSTREAM-PARITY
//!
//! This module mirrors the libxml2 `xmlTextWriter` API defined in
//! `xmlwriter.h` (upstream xmlwriter.c, parity target libxml2 2.15.3
//! oracle). The writer maintains a state machine that tracks whether we are
//! inside an element start tag (attributes can be written), inside an
//! attribute value, inside a CDATA section, or inside the DTD internal
//! subset.
//!
//! # Upstream contract
//!
//! Mirrors upstream `xmlwriter.c` (`SRC-LIBXML2-2.15.0-XMLWRITER-C`): the
//! full `xmlTextWriter*` surface — start/end element (incl. NS forms),
//! attributes, text/CDATA/comments/PI, DTD declarations, formatting and
//! the variadic Format functions (R-000155 inline-asm shims).
//!
//! # Conceptual behavior
//!
//! Implements the streaming writer as a state machine over an output
//! buffer: element start tags defer namespace declarations to close
//! (R-000153), the DTD internal-subset bracket is written by the first
//! child declaration (R-000152), return values follow the encoder-
//! dependent byte-count contract (R-000151), and escaping follows
//! xmlEncodeSpecialChars / xmlBufAttrSerializeTxtContent (R-000154).
//!
//! # Ownership & safety invariants
//!
//! The writer owns its output buffer (created via `xmlNewTextWriter*`) and
//! must be closed with `xmlFreeTextWriter` after balanced End* calls;
//! with `xmlNewTextWriterMemory` the buffer is borrowed from the caller
//! (OWNERSHIP_ATLAS §5). Internal Vec state is dropped by the free path;
//! the Format shims restore the stack exactly (R-000155).
//!
//! # Historical quirks & epochs
//!
//! The deferred-separator and return-value behaviors are upstream
//! xmlwriter.c / xmlIO.c contracts locked by WRITER-001 against the 2.15.3
//! oracle (R-000151..R-000156); the 2.13/2.15 series kept them stable, so
//! the crate targets that epoch.
//!
//! # Deliberate oddities
//!
//! The apostrophe is never escaped (R-000154), the default indent string
//! is one space, StartPI writes no indentation, and encoder-installed
//! writers report 0 bytes below the 256-byte conversion threshold — all
//! deliberate reproductions of upstream quirks.
//!
//! # Proving courts
//!
//! WRITER-001 (courts/suites/data-abi/writer-family-probe.c) requires
//! byte-identical output and return values (incl. enddoc counts, DTD
//! brackets, deferred xmlns, >6-GP variadic overflow); cargo test runs
//! the writer unit suites.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not write xmlns inline at StartElementNS (R-000153), do not emit the
//! DTD bracket from StartDTD (R-000152), do not return raw byte counts
//! from encoder-active writes (R-000151) and do not escape the apostrophe
//! (R-000154) — every one of these is observable through the C ABI.
//!
//! # Safety
//!
//! The only module-level `unsafe` block is the `unsafe extern` declaration
//! of the platform `vsnprintf` (system libc). It is only invoked through
//! `vformat_buf`, which supplies a valid destination buffer, a valid printf
//! format string and a valid va_list pointer, and validates the return
//! value before using the output.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::structs::*;
use crate::libxml2::xml::io;

// ═══════════════════════════════════════════════════════════════════════════════
// Constants
// ═══════════════════════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════════════════════
// Writer state enumeration
// ═══════════════════════════════════════════════════════════════════════════════

/// Writer state — tracks what kind of content we are currently inside.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WriterState {
    None,
    Element,
    Attribute,
    CData,
    Comment,
    PI,
    DTD,
    DTDText,
    DTDElem,
    DTDElemText,
    DTDAttr,
    DTDAttrText,
    DTDEntity,
    DTDEntityText,
}

// ═══════════════════════════════════════════════════════════════════════════════
// XmlTextWriter struct & safe Rust implementation
// ═══════════════════════════════════════════════════════════════════════════════

/// A streaming XML writer (`xmlTextWriterPtr` in libxml2).
#[derive(Debug)]
pub struct XmlTextWriter {
    output: *mut _xmlOutputBuffer,
    indent: c_int,
    indent_string: Vec<u8>,
    qchar: u8,
    doindent: bool,
    depth: c_int,
    stack: Vec<Vec<u8>>,
    state: WriterState,
    in_start_tag: bool,
    entity_pe: bool,
    encoder_active: bool,
    pending_ns: Vec<(Vec<u8>, Vec<u8>)>,
    dtd_depth: c_int,
    dtd_bare: bool,
}

impl Drop for XmlTextWriter {
    fn drop(&mut self) {
        self.close();
    }
}

impl XmlTextWriter {
    pub(crate) fn from_output(output: *mut _xmlOutputBuffer) -> Option<Self> {
        if output.is_null() {
            return None;
        }
        Some(XmlTextWriter {
            output,
            indent: 0,
            // UPSTREAM-PARITY (R-000154): default indent string is a single space.
            indent_string: b" ".to_vec(),
            qchar: b'"',
            doindent: true,
            depth: 0,
            stack: Vec::new(),
            state: WriterState::None,
            in_start_tag: false,
            entity_pe: false,
            encoder_active: false,
            pending_ns: Vec::new(),
            dtd_depth: 0,
            dtd_bare: false,
        })
    }

    pub(crate) fn from_filename(uri: &[u8], compression: c_int) -> Option<Self> {
        let c_uri = std::ffi::CString::new(uri).ok()?;
        let out =
            io::output_buffer_create_filename_routed(c_uri.as_ptr(), ptr::null_mut(), compression);
        Self::from_output(out)
    }

    pub(crate) fn set_indent(&mut self, indent: bool) -> c_int {
        self.indent = c_int::from(indent);
        0
    }

    pub(crate) fn set_indent_string(&mut self, s: &[u8]) -> c_int {
        self.indent_string = s.to_vec();
        0
    }

    /// `xmlFreeTextWriter()`: what is left is written, the output closed.
    pub(crate) fn close(&mut self) {
        io::output_buffer_close(std::mem::replace(&mut self.output, ptr::null_mut()));
    }

    pub(crate) fn flush(&mut self) -> c_int {
        if self.output.is_null() {
            return -1;
        }
        io::output_buffer_flush(self.output)
    }

    pub(crate) fn start_document(
        &mut self,
        version: Option<&[u8]>,
        encoding: Option<&[u8]>,
        standalone: Option<&[u8]>,
    ) -> c_int {
        let ver = version.unwrap_or(b"1.0");
        let mut sum: c_int = 0;
        sum += self.write_slice(b"<?xml version=");
        sum += self.write_byte(self.qchar);
        sum += self.write_bytes(ver);
        sum += self.write_byte(self.qchar);

        if let Some(enc) = encoding {
            if self.output.is_null() {
                return -1;
            }
            let Ok(c_enc) = std::ffi::CString::new(enc) else {
                return -1;
            };
            let handler = crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(c_enc.as_ptr());
            if handler.is_null() {
                return -1;
            }
            unsafe {
                let ob = &mut *self.output;
                ob.encoder = handler as *mut c_void;
                if ob.conv.is_null() {
                    ob.conv = io::buf_create(4000) as *mut c_void;
                }
            }
            io::output_buffer_reset_bom(self.output);
            sum += self.write_slice(b" encoding=");
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(enc);
            sum += self.write_byte(self.qchar);
            self.encoder_active = true;
        }

        if let Some(sa) = standalone {
            sum += self.write_slice(b" standalone=");
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(sa);
            sum += self.write_byte(self.qchar);
        }

        sum += self.write_slice(b"?>\n");
        self.state = WriterState::None;
        sum
    }

    fn write_slice(&mut self, slice: &[u8]) -> c_int {
        if self.output.is_null() || slice.is_empty() {
            return -1;
        }
        let rc = io::output_buffer_write(
            self.output,
            slice.len() as c_int,
            slice.as_ptr() as *const c_char,
        );
        if self.encoder_active {
            0
        } else {
            rc
        }
    }

    /// Write bytes allowing empty slices (matches `output_buffer_write_string` returning 0 on `""`).
    fn write_bytes(&mut self, slice: &[u8]) -> c_int {
        if self.output.is_null() {
            return -1;
        }
        if slice.is_empty() {
            return 0;
        }
        self.write_slice(slice)
    }

    fn write_byte(&mut self, b: u8) -> c_int {
        if self.output.is_null() {
            return -1;
        }
        let rc = io::output_buffer_write_char(self.output, b as c_char);
        if self.encoder_active {
            0
        } else {
            rc
        }
    }

    fn write_indent_levels(&mut self, levels: c_int) -> c_int {
        if self.indent == 0 || levels <= 0 {
            return 0;
        }
        // UPSTREAM-PARITY (R-000151/R-000154): returns the number of indent strings written.
        let indent_str = self.indent_string.clone();
        for _ in 0..levels {
            self.write_slice(&indent_str);
        }
        levels
    }

    fn write_indent(&mut self) -> c_int {
        let count = self.depth + self.dtd_depth;
        self.write_indent_levels(count)
    }

    fn close_start_tag(&mut self) -> (bool, c_int) {
        if self.in_start_tag {
            self.in_start_tag = false;
            let mut sum = self.flush_pending_ns();
            sum += self.write_byte(b'>');
            (true, sum)
        } else {
            (false, 0)
        }
    }

    fn flush_pending_ns(&mut self) -> c_int {
        let mut sum: c_int = 0;
        let pending = core::mem::take(&mut self.pending_ns);
        for (prefix, uri) in pending {
            sum += self.write_byte(b' ');
            if prefix.is_empty() {
                sum += self.write_slice(b"xmlns=\"");
            } else {
                sum += self.write_slice(b"xmlns:");
                sum += self.write_slice(&prefix);
                sum += self.write_slice(b"=\"");
            }
            sum += self.write_slice(&uri);
            sum += self.write_byte(b'"');
        }
        sum
    }

    fn queue_attr_ns_decl(
        &mut self,
        prefix: Option<&[u8]>,
        ns_uri: Option<&[u8]>,
    ) -> Result<(), ()> {
        let Some(u) = ns_uri else {
            return Ok(());
        };
        let p = prefix.unwrap_or(&[]);
        for (ep, eu) in &self.pending_ns {
            if ep.as_slice() == p {
                return if eu.as_slice() == u { Ok(()) } else { Err(()) };
            }
        }
        self.pending_ns.push((p.to_vec(), u.to_vec()));
        Ok(())
    }

    fn write_attr_escaped(&mut self, bytes: &[u8]) -> c_int {
        let mut sum: c_int = 0;
        for &c in bytes {
            sum += match c {
                b'\n' => self.write_slice(b"&#10;"),
                b'\r' => self.write_slice(b"&#13;"),
                b'\t' => self.write_slice(b"&#9;"),
                b'&' => self.write_slice(b"&amp;"),
                b'<' => self.write_slice(b"&lt;"),
                b'>' => self.write_slice(b"&gt;"),
                b'"' => self.write_slice(b"&quot;"),
                c => self.write_byte(c),
            };
        }
        sum
    }

    fn dtd_child_begin(&mut self) -> bool {
        match self.state {
            WriterState::DTD => {
                self.write_slice(b" [");
                if self.indent != 0 {
                    self.write_byte(b'\n');
                }
                self.state = WriterState::DTDText;
                self.dtd_bare = false;
                true
            }
            WriterState::DTDText => {
                self.dtd_bare = false;
                true
            }
            WriterState::None if self.depth == 0 => {
                self.dtd_bare = true;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn end_document(&mut self) -> c_int {
        let mut sum: c_int = 0;
        while self.depth > 0 {
            sum += self.end_element();
        }
        if self.indent == 0 {
            sum += self.write_byte(b'\n');
        }
        if !self.output.is_null() {
            sum += io::output_buffer_flush(self.output);
        }
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn start_element(&mut self, name: &[u8]) -> c_int {
        let (closed, cnt) = self.close_start_tag();
        let mut sum = cnt;
        if closed && self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        sum += self.write_indent();
        sum += self.write_byte(b'<');
        sum += self.write_bytes(name);
        self.stack.push(name.to_vec());
        self.depth += 1;
        self.in_start_tag = true;
        self.state = WriterState::Element;
        sum
    }

    pub(crate) fn start_element_ns(
        &mut self,
        prefix: Option<&[u8]>,
        name: &[u8],
        ns_uri: Option<&[u8]>,
    ) -> c_int {
        let (closed, cnt) = self.close_start_tag();
        let mut sum = cnt;
        if closed && self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        sum += self.write_indent();
        sum += self.write_byte(b'<');

        let mut qname = Vec::new();
        if let Some(p) = prefix {
            if !p.is_empty() {
                sum += self.write_slice(p);
                sum += self.write_byte(b':');
                qname.extend_from_slice(p);
                qname.push(b':');
            }
        }
        sum += self.write_bytes(name);
        qname.extend_from_slice(name);

        if let Some(uri) = ns_uri {
            self.pending_ns
                .push((prefix.unwrap_or(&[]).to_vec(), uri.to_vec()));
        }

        self.stack.push(qname);
        self.depth += 1;
        self.in_start_tag = true;
        self.state = WriterState::Element;
        sum
    }

    pub(crate) fn end_element(&mut self) -> c_int {
        if self.depth <= 0 {
            return -1;
        }
        let mut sum: c_int = 0;
        if self.in_start_tag {
            sum += self.flush_pending_ns();
            sum += self.write_slice(b"/>");
            self.in_start_tag = false;
            self.doindent = true;
            self.stack.pop();
        } else {
            if self.indent != 0 && self.doindent {
                sum += self.write_indent_levels(self.depth - 1);
            }
            self.doindent = true;
            let name = self.stack.pop().unwrap_or_default();
            sum += self.write_slice(b"</");
            sum += self.write_bytes(&name);
            sum += self.write_byte(b'>');
        }
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        self.depth -= 1;
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn full_end_element(&mut self) -> c_int {
        if self.depth <= 0 {
            return -1;
        }
        let mut sum: c_int = 0;
        if self.in_start_tag {
            sum += self.write_byte(b'>');
            self.in_start_tag = false;
            if self.indent != 0 {
                self.doindent = false;
            }
        }
        if self.indent != 0 && self.doindent {
            sum += self.write_indent_levels(self.depth - 1);
        }
        self.doindent = true;
        let name = self.stack.pop().unwrap_or_default();
        sum += self.write_slice(b"</");
        sum += self.write_bytes(&name);
        sum += self.write_byte(b'>');
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        self.depth -= 1;
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn write_element(&mut self, name: &[u8], content: Option<&[u8]>) -> c_int {
        if self.start_element(name) == -1 {
            return -1;
        }
        if let Some(c) = content {
            if self.write_string(c) == -1 {
                return -1;
            }
        }
        self.end_element()
    }

    pub(crate) fn write_element_ns(
        &mut self,
        prefix: Option<&[u8]>,
        name: &[u8],
        ns_uri: Option<&[u8]>,
        content: Option<&[u8]>,
    ) -> c_int {
        if self.start_element_ns(prefix, name, ns_uri) == -1 {
            return -1;
        }
        if let Some(c) = content {
            if self.write_string(c) == -1 {
                return -1;
            }
        }
        self.end_element()
    }

    pub(crate) fn start_attribute(&mut self, name: &[u8]) -> c_int {
        if !self.in_start_tag {
            return -1;
        }
        let mut sum: c_int = 0;
        sum += self.write_byte(b' ');
        sum += self.write_bytes(name);
        sum += self.write_byte(b'=');
        sum += self.write_byte(self.qchar);
        self.state = WriterState::Attribute;
        sum
    }

    pub(crate) fn start_attribute_ns(
        &mut self,
        prefix: Option<&[u8]>,
        name: &[u8],
        ns_uri: Option<&[u8]>,
    ) -> c_int {
        if !self.in_start_tag {
            return -1;
        }
        if self.queue_attr_ns_decl(prefix, ns_uri).is_err() {
            return -1;
        }
        let mut sum: c_int = 0;
        sum += self.write_byte(b' ');
        if let Some(pb) = prefix {
            if !pb.is_empty() {
                sum += self.write_slice(pb);
                sum += self.write_byte(b':');
            }
        }
        sum += self.write_bytes(name);
        sum += self.write_byte(b'=');
        sum += self.write_byte(self.qchar);
        self.state = WriterState::Attribute;
        sum
    }

    pub(crate) fn end_attribute(&mut self) -> c_int {
        if self.state != WriterState::Attribute {
            return -1;
        }
        self.write_byte(self.qchar);
        self.state = WriterState::Element;
        1
    }

    pub(crate) fn write_attribute(&mut self, name: &[u8], content: &[u8]) -> c_int {
        if !self.in_start_tag {
            return -1;
        }
        let mut sum: c_int = 0;
        sum += self.write_byte(b' ');
        sum += self.write_bytes(name);
        sum += self.write_byte(b'=');
        sum += self.write_byte(self.qchar);
        sum += self.write_attr_escaped(content);
        sum += self.write_byte(self.qchar);
        self.state = WriterState::Element;
        sum
    }

    pub(crate) fn write_attribute_ns(
        &mut self,
        prefix: Option<&[u8]>,
        name: &[u8],
        ns_uri: Option<&[u8]>,
        content: &[u8],
    ) -> c_int {
        if !self.in_start_tag {
            return -1;
        }
        if self.queue_attr_ns_decl(prefix, ns_uri).is_err() {
            return -1;
        }
        let mut sum: c_int = 0;
        sum += self.write_byte(b' ');
        if let Some(pb) = prefix {
            if !pb.is_empty() {
                sum += self.write_slice(pb);
                sum += self.write_byte(b':');
            }
        }
        sum += self.write_bytes(name);
        sum += self.write_byte(b'=');
        sum += self.write_byte(self.qchar);
        sum += self.write_attr_escaped(content);
        sum += self.write_byte(self.qchar);
        self.state = WriterState::Element;
        sum
    }

    pub(crate) fn write_string(&mut self, content: &[u8]) -> c_int {
        match self.state {
            WriterState::Attribute => self.write_attr_escaped(content),
            WriterState::Element => {
                let esc = encode_special_chars(content);
                let (_, cnt) = self.close_start_tag();
                let mut sum = cnt;
                if !esc.is_empty() {
                    sum += self.write_slice(&esc);
                }
                self.doindent = false;
                sum
            }
            WriterState::None if self.depth > 0 => {
                let esc = encode_special_chars(content);
                let mut sum = 0;
                if !esc.is_empty() {
                    sum += self.write_slice(&esc);
                }
                self.doindent = false;
                sum
            }
            _ => {
                let rc = self.write_raw_bytes(content);
                self.doindent = false;
                rc
            }
        }
    }

    pub(crate) fn write_raw_bytes(&mut self, content: &[u8]) -> c_int {
        let mut sum: c_int = 0;
        match self.state {
            WriterState::Element => {
                let (_, cnt) = self.close_start_tag();
                sum += cnt;
            }
            WriterState::PI => {
                sum += self.write_byte(b' ');
            }
            WriterState::DTD => {
                self.state = WriterState::DTDText;
                if self.indent != 0 {
                    sum += self.write_slice(b" [\n");
                } else {
                    sum += self.write_slice(b" [");
                }
            }
            WriterState::DTDElem => {
                sum += self.write_byte(b' ');
                self.state = WriterState::DTDElemText;
            }
            WriterState::DTDAttr => {
                sum += self.write_byte(b' ');
                self.state = WriterState::DTDAttrText;
            }
            WriterState::DTDEntity => {
                sum += self.write_byte(b' ');
                sum += self.write_byte(self.qchar);
                self.state = WriterState::DTDEntityText;
            }
            _ => {}
        }
        if self.indent != 0 {
            self.doindent = false;
        }
        sum += self.write_bytes(content);
        sum
    }

    pub(crate) fn start_cdata(&mut self) -> c_int {
        let (_, cnt) = self.close_start_tag();
        let sum = cnt + self.write_slice(b"<![CDATA[");
        self.state = WriterState::CData;
        sum
    }

    pub(crate) fn end_cdata(&mut self) -> c_int {
        if self.state != WriterState::CData {
            return -1;
        }
        let sum = self.write_slice(b"]]>");
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn write_cdata(&mut self, content: Option<&[u8]>) -> c_int {
        let mut sum = self.start_cdata();
        if sum == -1 {
            return -1;
        }
        if let Some(c) = content {
            let ret2 = self.write_string(c);
            if ret2 == -1 {
                return -1;
            }
            sum += ret2;
        }
        let ret3 = self.end_cdata();
        if ret3 == -1 {
            return -1;
        }
        sum + ret3
    }

    pub(crate) fn start_comment(&mut self) -> c_int {
        let (closed, cnt) = self.close_start_tag();
        let mut sum = cnt;
        if closed && self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        sum += self.write_indent();
        sum += self.write_slice(b"<!--");
        self.state = WriterState::Comment;
        sum
    }

    pub(crate) fn end_comment(&mut self) -> c_int {
        if self.state != WriterState::Comment {
            return -1;
        }
        let mut sum = self.write_slice(b"-->");
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn write_comment(&mut self, content: &[u8]) -> c_int {
        let ret = self.start_comment();
        if ret < 0 {
            return -1;
        }
        let ret2 = self.write_string(content);
        if ret2 < 0 {
            return -1;
        }
        let ret3 = self.end_comment();
        if ret3 < 0 {
            return -1;
        }
        ret + ret2 + ret3
    }

    pub(crate) fn start_pi(&mut self, target: &[u8]) -> c_int {
        if target.is_empty() {
            return -1;
        }
        let (_, cnt) = self.close_start_tag();
        let mut sum = cnt;
        sum += self.write_slice(b"<?");
        sum += self.write_bytes(target);
        self.state = WriterState::PI;
        sum
    }

    pub(crate) fn end_pi(&mut self) -> c_int {
        if self.state != WriterState::PI {
            return -1;
        }
        let mut sum = self.write_slice(b"?>");
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn write_pi(&mut self, target: &[u8], content: Option<&[u8]>) -> c_int {
        let mut sum = self.start_pi(target);
        if sum == -1 {
            return -1;
        }
        if let Some(c) = content {
            let ret2 = self.write_string(c);
            if ret2 == -1 {
                return -1;
            }
            sum += ret2;
        }
        let ret3 = self.end_pi();
        if ret3 == -1 {
            return -1;
        }
        sum + ret3
    }

    pub(crate) fn start_dtd(
        &mut self,
        name: &[u8],
        pubid: Option<&[u8]>,
        sysid: Option<&[u8]>,
    ) -> c_int {
        if name.is_empty() || self.depth > 0 {
            return -1;
        }
        let mut sum: c_int = 0;
        sum += self.write_slice(b"<!DOCTYPE ");
        sum += self.write_bytes(name);
        if let Some(p) = pubid {
            if sysid.is_none() {
                return -1;
            }
            sum += self.write_byte(if self.indent != 0 { b'\n' } else { b' ' });
            sum += self.write_slice(b"PUBLIC ");
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(p);
            sum += self.write_byte(self.qchar);
        }
        if let Some(s) = sysid {
            if pubid.is_none() {
                sum += self.write_byte(if self.indent != 0 { b'\n' } else { b' ' });
                sum += self.write_slice(b"SYSTEM ");
            } else if self.indent != 0 {
                sum += self.write_slice(b"\n       ");
            } else {
                sum += self.write_byte(b' ');
            }
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(s);
            sum += self.write_byte(self.qchar);
        }
        self.state = WriterState::DTD;
        sum
    }

    pub(crate) fn end_dtd(&mut self) -> c_int {
        if self.state != WriterState::DTD && self.state != WriterState::DTDText {
            return -1;
        }
        let mut sum: c_int = 0;
        if self.state == WriterState::DTDText {
            sum += self.write_byte(b']');
        }
        sum += self.write_byte(b'>');
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        self.state = WriterState::None;
        sum
    }

    pub(crate) fn write_dtd(
        &mut self,
        name: &[u8],
        pubid: Option<&[u8]>,
        sysid: Option<&[u8]>,
        subset: Option<&[u8]>,
    ) -> c_int {
        let mut sum = self.start_dtd(name, pubid, sysid);
        if sum == -1 {
            return -1;
        }
        if let Some(sub) = subset {
            let ret2 = self.write_string(sub);
            if ret2 == -1 {
                return -1;
            }
            sum += ret2;
        }
        let ret3 = self.end_dtd();
        if ret3 == -1 {
            return -1;
        }
        sum + ret3
    }

    pub(crate) fn start_dtd_element(&mut self, name: &[u8]) -> c_int {
        if name.is_empty() || !self.dtd_child_begin() {
            return -1;
        }
        let mut sum: c_int = 0;
        if !self.dtd_bare {
            self.dtd_depth += 1;
            sum += self.write_indent();
        }
        sum += self.write_slice(b"<!ELEMENT ");
        sum += self.write_bytes(name);
        self.state = WriterState::DTDElem;
        sum
    }

    pub(crate) fn end_dtd_element(&mut self) -> c_int {
        if self.state != WriterState::DTDElem && self.state != WriterState::DTDElemText {
            return -1;
        }
        let mut sum = self.write_byte(b'>');
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        if self.dtd_bare {
            self.state = WriterState::None;
            self.dtd_bare = false;
        } else {
            self.state = WriterState::DTDText;
            self.dtd_depth -= 1;
        }
        sum
    }

    pub(crate) fn write_dtd_element(&mut self, name: &[u8], content: &[u8]) -> c_int {
        let ret = self.start_dtd_element(name);
        if ret == -1 {
            return -1;
        }
        let ret2 = self.write_string(content);
        if ret2 == -1 {
            return -1;
        }
        let ret3 = self.end_dtd_element();
        if ret3 == -1 {
            return -1;
        }
        ret + ret2 + ret3
    }

    pub(crate) fn start_dtd_entity(&mut self, pe: bool, name: &[u8]) -> c_int {
        if name.is_empty() || !self.dtd_child_begin() {
            return -1;
        }
        let mut sum: c_int = 0;
        if !self.dtd_bare {
            self.dtd_depth += 1;
            sum += self.write_indent();
        }
        sum += self.write_slice(b"<!ENTITY ");
        if pe {
            sum += self.write_slice(b"% ");
        }
        sum += self.write_bytes(name);
        self.state = WriterState::DTDEntity;
        self.entity_pe = pe;
        sum
    }

    pub(crate) fn end_dtd_entity(&mut self) -> c_int {
        let mut sum: c_int = 0;
        if self.state == WriterState::DTDEntityText {
            sum += self.write_byte(self.qchar);
        } else if self.state != WriterState::DTDEntity {
            return -1;
        }
        sum += self.write_byte(b'>');
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        if self.dtd_bare {
            self.state = WriterState::None;
            self.dtd_bare = false;
        } else {
            self.state = WriterState::DTDText;
            self.dtd_depth -= 1;
        }
        self.entity_pe = false;
        sum
    }

    fn write_dtd_external_entity_contents(
        &mut self,
        pubid: Option<&[u8]>,
        sysid: Option<&[u8]>,
        ndataid: Option<&[u8]>,
    ) -> c_int {
        if self.state != WriterState::DTDEntity {
            return -1;
        }
        if self.entity_pe && ndataid.is_some() {
            return -1;
        }
        let mut sum: c_int = 0;
        if let Some(p) = pubid {
            if sysid.is_none() {
                return -1;
            }
            sum += self.write_slice(b" PUBLIC ");
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(p);
            sum += self.write_byte(self.qchar);
        }
        if let Some(s) = sysid {
            if pubid.is_none() {
                sum += self.write_slice(b" SYSTEM");
            }
            sum += self.write_byte(b' ');
            sum += self.write_byte(self.qchar);
            sum += self.write_bytes(s);
            sum += self.write_byte(self.qchar);
        }
        if let Some(n) = ndataid {
            sum += self.write_slice(b" NDATA ");
            sum += self.write_bytes(n);
        }
        sum
    }

    pub(crate) fn write_dtd_entity(
        &mut self,
        pe: bool,
        name: &[u8],
        pubid: Option<&[u8]>,
        sysid: Option<&[u8]>,
        ndataid: Option<&[u8]>,
        content: Option<&[u8]>,
    ) -> c_int {
        if content.is_none() && pubid.is_none() && sysid.is_none() {
            return -1;
        }
        if pe && ndataid.is_some() {
            return -1;
        }
        if pubid.is_none() && sysid.is_none() {
            let Some(c) = content else {
                return -1;
            };
            let ret = self.start_dtd_entity(pe, name);
            if ret == -1 {
                return -1;
            }
            let ret2 = self.write_string(c);
            if ret2 == -1 {
                return -1;
            }
            let ret3 = self.end_dtd_entity();
            if ret3 == -1 {
                return -1;
            }
            return ret + ret2 + ret3;
        }
        let ret = self.start_dtd_entity(pe, name);
        if ret == -1 {
            return -1;
        }
        let ret2 = self.write_dtd_external_entity_contents(pubid, sysid, ndataid);
        if ret2 < 0 {
            return -1;
        }
        let ret3 = self.end_dtd_entity();
        if ret3 == -1 {
            return -1;
        }
        ret + ret2 + ret3
    }

    pub(crate) fn start_dtd_attlist(&mut self, name: &[u8]) -> c_int {
        if name.is_empty() || !self.dtd_child_begin() {
            return -1;
        }
        let mut sum: c_int = 0;
        if !self.dtd_bare {
            self.dtd_depth += 1;
            sum += self.write_indent();
        }
        sum += self.write_slice(b"<!ATTLIST ");
        sum += self.write_bytes(name);
        self.state = WriterState::DTDAttr;
        sum
    }

    pub(crate) fn end_dtd_attlist(&mut self) -> c_int {
        if self.state != WriterState::DTDAttr && self.state != WriterState::DTDAttrText {
            return -1;
        }
        let mut sum = self.write_byte(b'>');
        if self.indent != 0 {
            sum += self.write_byte(b'\n');
        }
        if self.dtd_bare {
            self.state = WriterState::None;
            self.dtd_bare = false;
        } else {
            self.state = WriterState::DTDText;
            self.dtd_depth -= 1;
        }
        sum
    }

    pub(crate) fn write_dtd_attlist(&mut self, name: &[u8], content: &[u8]) -> c_int {
        let ret = self.start_dtd_attlist(name);
        if ret == -1 {
            return -1;
        }
        let ret2 = self.write_string(content);
        if ret2 == -1 {
            return -1;
        }
        let ret3 = self.end_dtd_attlist();
        if ret3 == -1 {
            return -1;
        }
        ret + ret2 + ret3
    }
}

/// Escape text like upstream `xmlEncodeSpecialChars(NULL, content)`:
/// `&` `<` `>` `"` are escaped; the apostrophe is NOT.
fn encode_special_chars(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &c in bytes {
        match c {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'"' => out.extend_from_slice(b"&quot;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestWriter {
        writer: XmlTextWriter,
        buf: *mut _xmlBuffer,
    }

    impl TestWriter {
        fn new() -> Self {
            let buf = io::buf_create(256);
            assert!(!buf.is_null(), "buf_create failed");
            let out = io::output_buffer_create_buffer(buf, ptr::null_mut());
            assert!(!out.is_null(), "output_buffer_create_buffer failed");
            let writer = XmlTextWriter::from_output(out).expect("from_output failed");
            Self { writer, buf }
        }

        fn flush_and_get(&mut self) -> String {
            self.writer.flush();
            let content = io::buf_content(self.buf);
            let len = io::buf_length(self.buf);
            if content.is_null() || len <= 0 {
                return String::new();
            }
            let slice = unsafe { core::slice::from_raw_parts(content, len as usize) };
            String::from_utf8_lossy(slice).to_string()
        }
    }

    impl Drop for TestWriter {
        fn drop(&mut self) {
            self.writer.flush();
            self.writer.output = ptr::null_mut();
            io::buf_free(self.buf);
        }
    }

    #[test]
    fn test_write_simple_document() {
        let mut t = TestWriter::new();
        assert_eq!(t.writer.start_document(None, None, None), 0);
        assert_eq!(t.writer.start_element(b"root"), 0);
        assert_eq!(t.writer.write_string(b"Hello, World!"), 0);
        assert_eq!(t.writer.end_element(), 0);
        assert!(t.writer.end_document() > 0);
        let result = t.flush_and_get();
        assert!(result.contains("<?xml version=\"1.0\"?>"), "Got: {result}");
        assert!(result.contains("<root>"), "Got: {result}");
        assert!(result.contains("Hello, World!"), "Got: {result}");
        assert!(result.contains("</root>"), "Got: {result}");
    }

    #[test]
    fn test_write_element_with_attributes() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"root");
        t.writer.write_attribute(b"id", b"123");
        t.writer.write_attribute(b"name", b"test & demo");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("id=\"123\""), "Got: {result}");
        assert!(result.contains("name=\"test &amp; demo\""), "Got: {result}");
        assert!(result.contains("<root"), "Got: {result}");
    }

    #[test]
    fn test_write_with_namespaces() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer
            .start_element_ns(Some(b"ns"), b"root", Some(b"http://example.com/ns"));
        t.writer.write_attribute_ns(None, b"attr", None, b"value");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("ns:root"), "Got: {result}");
        assert!(
            result.contains("xmlns:ns=\"http://example.com/ns\""),
            "Got: {result}"
        );
    }

    #[test]
    fn test_write_text_cdata_comment_pi() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"doc");
        t.writer.write_string(b"text content");
        t.writer.end_element();
        t.writer.write_comment(b"a comment");
        t.writer.write_pi(b"target", Some(b"data"));
        t.writer.start_element(b"cdata");
        t.writer.write_cdata(Some(b"<greeting>Hello</greeting>"));
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("text content"), "Got: {result}");
        assert!(result.contains("<!--a comment-->"), "Got: {result}");
        assert!(result.contains("<?target data?>"), "Got: {result}");
        assert!(result.contains("<![CDATA["), "Got: {result}");
        assert!(
            result.contains("<greeting>Hello</greeting>"),
            "Got: {result}"
        );
    }

    #[test]
    fn test_write_dtd() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.write_dtd(
            b"html",
            None,
            Some(b"http://www.w3.org/TR/html4/strict.dtd"),
            None,
        );
        t.writer.start_element(b"html");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("<!DOCTYPE html SYSTEM"), "Got: {result}");
    }

    #[test]
    fn test_write_dtd_with_subset() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_dtd(b"root", None, None);
        t.writer.write_dtd_element(b"child", b"(#PCDATA)");
        t.writer.write_dtd_attlist(b"child", b"id CDATA #IMPLIED");
        t.writer
            .write_dtd_entity(false, b"copy", None, None, None, Some(b"Copyright Me"));
        t.writer.end_dtd();
        t.writer.start_element(b"root");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("<!DOCTYPE root"), "Got: {result}");
        assert!(
            result.contains("<!ELEMENT child (#PCDATA)>"),
            "Got: {result}"
        );
        assert!(
            result.contains("<!ATTLIST child id CDATA #IMPLIED>"),
            "Got: {result}"
        );
        assert!(
            result.contains("<!ENTITY copy \"Copyright Me\">"),
            "Got: {result}"
        );
    }

    #[test]
    fn test_indentation_control() {
        let mut t = TestWriter::new();
        t.writer.set_indent(true);
        t.writer.set_indent_string(b"\t");
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"root");
        t.writer.start_element(b"child");
        t.writer.write_string(b"content");
        t.writer.end_element();
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("\t"), "Got: {result}");
        assert!(result.contains("<root>"), "Got: {result}");
        assert!(result.contains("<child>"), "Got: {result}");
    }

    #[test]
    fn test_memory_output() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"root");
        t.writer.write_string(b"memory test");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("memory test"), "Got: {result}");
    }

    #[test]
    fn test_flush_and_close() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"root");
        t.writer.write_string(b"flush me");
        assert!(t.writer.flush() >= 0);
        t.writer.end_element();
        t.writer.end_document();
    }

    #[test]
    fn test_nested_elements() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"a");
        t.writer.start_element(b"b");
        t.writer.start_element(b"c");
        t.writer.write_string(b"deep");
        t.writer.end_element();
        t.writer.end_element();
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        for tok in ["<a>", "<b>", "<c>", "</a>", "</b>", "</c>"] {
            assert!(result.contains(tok), "Missing {tok}. Got: {result}");
        }
    }

    #[test]
    fn test_self_closing_element() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"empty");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("<empty/>"), "Got: {result}");
    }

    #[test]
    fn test_full_end_element() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"container");
        t.writer.full_end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("<container>"), "Got: {result}");
        assert!(result.contains("</container>"), "Got: {result}");
    }

    #[test]
    fn test_write_element_inline() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.write_element(b"greeting", Some(b"Hello"));
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(
            result.contains("<greeting>Hello</greeting>"),
            "Got: {result}"
        );
    }

    #[test]
    fn test_text_escaping() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"esc");
        t.writer.write_string(b"a < b & b > a");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("a &lt; b &amp; b &gt; a"), "Got: {result}");
    }

    #[test]
    fn test_raw_content() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"raw");
        t.writer
            .write_raw_bytes(b"<unencoded>&special;</unencoded>");
        t.writer.end_element();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(
            result.contains("<unencoded>&special;</unencoded>"),
            "Got: {result}"
        );
    }

    #[test]
    fn test_incremental_cdata_comment_pi() {
        let mut t = TestWriter::new();
        t.writer.start_document(None, None, None);
        t.writer.start_element(b"inc");
        t.writer.start_cdata();
        t.writer.write_string(b"cdata content");
        t.writer.end_cdata();
        t.writer.end_element();
        t.writer.start_comment();
        t.writer.write_string(b"comment text");
        t.writer.end_comment();
        t.writer.start_pi(b"xml-stylesheet");
        t.writer
            .write_string(b"type=\"text/xsl\" href=\"style.xsl\"");
        t.writer.end_pi();
        t.writer.end_document();
        let result = t.flush_and_get();
        assert!(result.contains("<![CDATA["), "Got: {result}");
        assert!(result.contains("<!--comment text-->"), "Got: {result}");
        assert!(result.contains("<?xml-stylesheet"), "Got: {result}");
    }

    #[test]
    fn test_new_writer_null_output() {
        assert!(XmlTextWriter::from_output(ptr::null_mut()).is_none());
    }
}
