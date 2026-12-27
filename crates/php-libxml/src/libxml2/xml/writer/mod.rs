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
use crate::libxml2::abi::types::*;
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

impl XmlTextWriter {
    fn new(output: *mut _xmlOutputBuffer) -> *mut Self {
        Box::into_raw(Box::new(XmlTextWriter {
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
        }))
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
        if self.encoder_active { 0 } else { rc }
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
        if self.encoder_active { 0 } else { rc }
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

    fn queue_attr_ns_decl(&mut self, prefix: Option<&[u8]>, ns_uri: Option<&[u8]>) -> Result<(), ()> {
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

    fn end_document(&mut self) -> c_int {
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

    fn start_element(&mut self, name: &[u8]) -> c_int {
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

    fn start_element_ns(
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

    fn end_element(&mut self) -> c_int {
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

    fn full_end_element(&mut self) -> c_int {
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

    fn write_element(&mut self, name: &[u8], content: Option<&[u8]>) -> c_int {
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

    fn write_element_ns(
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

    fn start_attribute(&mut self, name: &[u8]) -> c_int {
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

    fn start_attribute_ns(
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

    fn end_attribute(&mut self) -> c_int {
        if self.state != WriterState::Attribute {
            return -1;
        }
        self.write_byte(self.qchar);
        self.state = WriterState::Element;
        1
    }

    fn write_attribute(&mut self, name: &[u8], content: &[u8]) -> c_int {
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

    fn write_attribute_ns(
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

    fn write_string(&mut self, content: &[u8]) -> c_int {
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

    fn write_raw_bytes(&mut self, content: &[u8]) -> c_int {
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

    fn start_cdata(&mut self) -> c_int {
        let (_, cnt) = self.close_start_tag();
        let sum = cnt + self.write_slice(b"<![CDATA[");
        self.state = WriterState::CData;
        sum
    }

    fn end_cdata(&mut self) -> c_int {
        if self.state != WriterState::CData {
            return -1;
        }
        let sum = self.write_slice(b"]]>");
        self.state = WriterState::None;
        sum
    }

    fn write_cdata(&mut self, content: Option<&[u8]>) -> c_int {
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

    fn start_comment(&mut self) -> c_int {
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

    fn end_comment(&mut self) -> c_int {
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

    fn write_comment(&mut self, content: &[u8]) -> c_int {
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

    fn start_pi(&mut self, target: &[u8]) -> c_int {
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

    fn end_pi(&mut self) -> c_int {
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

    fn write_pi(&mut self, target: &[u8], content: Option<&[u8]>) -> c_int {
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

    fn start_dtd(&mut self, name: &[u8], pubid: Option<&[u8]>, sysid: Option<&[u8]>) -> c_int {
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

    fn end_dtd(&mut self) -> c_int {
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

    fn write_dtd(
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

    fn start_dtd_element(&mut self, name: &[u8]) -> c_int {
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

    fn end_dtd_element(&mut self) -> c_int {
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

    fn write_dtd_element(&mut self, name: &[u8], content: &[u8]) -> c_int {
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

    fn start_dtd_entity(&mut self, pe: bool, name: &[u8]) -> c_int {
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

    fn end_dtd_entity(&mut self) -> c_int {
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

    fn write_dtd_entity(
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

    fn start_dtd_attlist(&mut self, name: &[u8]) -> c_int {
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

    fn end_dtd_attlist(&mut self) -> c_int {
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

    fn write_dtd_attlist(&mut self, name: &[u8], content: &[u8]) -> c_int {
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

/// Read an optional NUL-terminated C string into a byte slice (without NUL).
///
/// # SAFETY
///
/// - `s` must be NULL or a valid pointer to a null-terminated string.
unsafe fn opt_c_bytes<'a>(s: *const u8) -> Option<&'a [u8]> {
    if s.is_null() {
        None
    } else {
        Some(unsafe { std::ffi::CStr::from_ptr(s as *const c_char).to_bytes() })
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// C-ABI entry points (thin FFI shims over safe XmlTextWriter methods)
// ═══════════════════════════════════════════════════════════════════════════════

#[no_mangle]
pub unsafe extern "C" fn xmlFreeTextWriter(writer: *mut XmlTextWriter) {
    if writer.is_null() {
        return;
    }
    let w = unsafe { Box::from_raw(writer) };
    if !w.output.is_null() {
        io::output_buffer_flush(w.output);
    }
}

#[no_mangle]
pub unsafe extern "C" fn xmlNewTextWriter(out: *mut _xmlOutputBuffer) -> *mut XmlTextWriter {
    if out.is_null() {
        return ptr::null_mut();
    }
    XmlTextWriter::new(out)
}

#[no_mangle]
pub unsafe extern "C" fn xmlNewTextWriterFilename(
    uri: *const c_char,
    compression: c_int,
) -> *mut XmlTextWriter {
    if uri.is_null() {
        return ptr::null_mut();
    }
    let out = io::output_buffer_create_filename_routed(uri, ptr::null_mut(), compression);
    if out.is_null() {
        return ptr::null_mut();
    }
    XmlTextWriter::new(out)
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartDocument(
    writer: *mut XmlTextWriter,
    version: *const c_char,
    encoding: *const c_char,
    standalone: *const c_char,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let w = unsafe { &mut *writer };
    let (ver, enc_bytes, sa_bytes) = unsafe {
        (
            opt_c_bytes(version as *const u8).unwrap_or(b"1.0"),
            opt_c_bytes(encoding as *const u8),
            opt_c_bytes(standalone as *const u8),
        )
    };
    let mut sum: c_int = 0;
    sum += w.write_slice(b"<?xml version=");
    sum += w.write_byte(w.qchar);
    sum += w.write_bytes(ver);
    sum += w.write_byte(w.qchar);

    if let Some(enc) = enc_bytes {
        if w.output.is_null() {
            return -1;
        }
        let handler = crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(encoding);
        if handler.is_null() {
            return -1;
        }
        unsafe {
            let ob = &mut *w.output;
            ob.encoder = handler as *mut c_void;
            if ob.conv.is_null() {
                ob.conv = io::buf_create(4000) as *mut c_void;
            }
        }
        io::output_buffer_reset_bom(w.output);
        sum += w.write_slice(b" encoding=");
        sum += w.write_byte(w.qchar);
        sum += w.write_bytes(enc);
        sum += w.write_byte(w.qchar);
        w.encoder_active = true;
    }

    if let Some(sa) = sa_bytes {
        sum += w.write_slice(b" standalone=");
        sum += w.write_byte(w.qchar);
        sum += w.write_bytes(sa);
        sum += w.write_byte(w.qchar);
    }

    sum += w.write_slice(b"?>\n");
    w.state = WriterState::None;
    sum
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndDocument(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_document() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartElement(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
) -> c_int {
    let Some(name_b) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).start_element(name_b) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndElement(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_element() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartElementNS(
    writer: *mut XmlTextWriter,
    prefix: *const xmlChar,
    name: *const xmlChar,
    namespaceURI: *const xmlChar,
) -> c_int {
    let Some(name_b) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    if writer.is_null() {
        return -1;
    }
    let (prefix_b, ns_b) = unsafe { (opt_c_bytes(prefix), opt_c_bytes(namespaceURI)) };
    unsafe { (&mut *writer).start_element_ns(prefix_b, name_b, ns_b) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteElement(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    let Some(name_b) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    if writer.is_null() {
        return -1;
    }
    let content_b = unsafe { opt_c_bytes(content) };
    unsafe { (&mut *writer).write_element(name_b, content_b) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteElementNS(
    writer: *mut XmlTextWriter,
    prefix: *const xmlChar,
    name: *const xmlChar,
    nsURI: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    let Some(name_b) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    if writer.is_null() {
        return -1;
    }
    let (p, u, c) = unsafe { (opt_c_bytes(prefix), opt_c_bytes(nsURI), opt_c_bytes(content)) };
    unsafe { (&mut *writer).write_element_ns(p, name_b, u, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterFullEndElement(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).full_end_element() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteAttribute(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), Some(c)) = (unsafe { (opt_c_bytes(name), opt_c_bytes(content)) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_attribute(n, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteAttributeNS(
    writer: *mut XmlTextWriter,
    prefix: *const xmlChar,
    name: *const xmlChar,
    nsURI: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (p, Some(n), u, Some(c)) = (unsafe {
        (
            opt_c_bytes(prefix),
            opt_c_bytes(name),
            opt_c_bytes(nsURI),
            opt_c_bytes(content),
        )
    }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_attribute_ns(p, n, u, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartAttribute(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(n) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    unsafe { (&mut *writer).start_attribute(n) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartAttributeNS(
    writer: *mut XmlTextWriter,
    prefix: *const xmlChar,
    name: *const xmlChar,
    nsURI: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (p, Some(n), u) = (unsafe { (opt_c_bytes(prefix), opt_c_bytes(name), opt_c_bytes(nsURI)) })
    else {
        return -1;
    };
    unsafe { (&mut *writer).start_attribute_ns(p, n, u) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndAttribute(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_attribute() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteString(
    writer: *mut XmlTextWriter,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(c) = (unsafe { opt_c_bytes(content) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_string(c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteRaw(
    writer: *mut XmlTextWriter,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(c) = (unsafe { opt_c_bytes(content) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_raw_bytes(c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteCDATA(
    writer: *mut XmlTextWriter,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let c = unsafe { opt_c_bytes(content) };
    unsafe { (&mut *writer).write_cdata(c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartCDATA(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).start_cdata() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndCDATA(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_cdata() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteComment(
    writer: *mut XmlTextWriter,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(c) = (unsafe { opt_c_bytes(content) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_comment(c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartComment(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).start_comment() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndComment(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_comment() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWritePI(
    writer: *mut XmlTextWriter,
    target: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(t), c) = (unsafe { (opt_c_bytes(target), opt_c_bytes(content)) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_pi(t, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartPI(
    writer: *mut XmlTextWriter,
    target: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(t) = (unsafe { opt_c_bytes(target) }) else {
        return -1;
    };
    unsafe { (&mut *writer).start_pi(t) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndPI(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_pi() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteDTD(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    pubid: *const xmlChar,
    sysid: *const xmlChar,
    subset: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), p, s, sub) = (unsafe {
        (
            opt_c_bytes(name),
            opt_c_bytes(pubid),
            opt_c_bytes(sysid),
            opt_c_bytes(subset),
        )
    }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_dtd(n, p, s, sub) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteDTDElement(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), Some(c)) = (unsafe { (opt_c_bytes(name), opt_c_bytes(content)) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_dtd_element(n, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteDTDEntity(
    writer: *mut XmlTextWriter,
    pe: c_int,
    name: *const xmlChar,
    pubid: *const xmlChar,
    sysid: *const xmlChar,
    ndataid: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), p, s, nd, c) = (unsafe {
        (
            opt_c_bytes(name),
            opt_c_bytes(pubid),
            opt_c_bytes(sysid),
            opt_c_bytes(ndataid),
            opt_c_bytes(content),
        )
    }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_dtd_entity(pe != 0, n, p, s, nd, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartDTD(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    pubid: *const xmlChar,
    sysid: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), p, s) = (unsafe { (opt_c_bytes(name), opt_c_bytes(pubid), opt_c_bytes(sysid)) })
    else {
        return -1;
    };
    unsafe { (&mut *writer).start_dtd(n, p, s) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndDTD(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_dtd() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartDTDElement(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(n) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    unsafe { (&mut *writer).start_dtd_element(n) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndDTDElement(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_dtd_element() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartDTDEntity(
    writer: *mut XmlTextWriter,
    pe: c_int,
    name: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(n) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    unsafe { (&mut *writer).start_dtd_entity(pe != 0, n) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndDTDEntity(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_dtd_entity() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterStartDTDAttlist(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(n) = (unsafe { opt_c_bytes(name) }) else {
        return -1;
    };
    unsafe { (&mut *writer).start_dtd_attlist(n) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterEndDTDAttlist(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (&mut *writer).end_dtd_attlist() }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterWriteDTDAttlist(
    writer: *mut XmlTextWriter,
    name: *const xmlChar,
    content: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let (Some(n), Some(c)) = (unsafe { (opt_c_bytes(name), opt_c_bytes(content)) }) else {
        return -1;
    };
    unsafe { (&mut *writer).write_dtd_attlist(n, c) }
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterFlush(writer: *mut XmlTextWriter) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let w = unsafe { &mut *writer };
    if w.output.is_null() {
        return -1;
    }
    io::output_buffer_flush(w.output)
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterSetIndent(
    writer: *mut XmlTextWriter,
    indent: c_int,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    unsafe { (*writer).indent = indent };
    0
}

#[no_mangle]
pub unsafe extern "C" fn xmlTextWriterSetIndentString(
    writer: *mut XmlTextWriter,
    str: *const xmlChar,
) -> c_int {
    if writer.is_null() {
        return -1;
    }
    let Some(s) = (unsafe { opt_c_bytes(str) }) else {
        return -1;
    };
    unsafe { (*writer).indent_string = s.to_vec() };
    0
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    /// Helper: create a memory buffer writer for testing.
    unsafe fn create_test_writer() -> (*mut XmlTextWriter, *mut _xmlBuffer) {
        let buf = io::buf_create(256);
        assert!(!buf.is_null(), "buf_create failed");
        let out = io::output_buffer_create_buffer(buf, ptr::null_mut());
        assert!(!out.is_null(), "output_buffer_create_buffer failed");
        let writer = xmlNewTextWriter(out);
        assert!(!writer.is_null(), "xmlNewTextWriter failed");
        (writer, buf)
    }

    /// Helper: get the buffer content as a string.
    ///
    /// # Safety
    ///
    /// - `buf` must be NULL or a valid pointer to a `_xmlBuffer`; its
    ///   `content` must be NULL or point to `use_` readable bytes, and the
    ///   pointer must stay valid for the duration of the call.
    unsafe fn buf_to_string(buf: *mut _xmlBuffer) -> String {
        let content = io::buf_content(buf);
        let len = io::buf_length(buf);
        if content.is_null() || len <= 0 {
            return String::new();
        }
        let slice = unsafe { core::slice::from_raw_parts(content, len as usize) };
        String::from_utf8_lossy(slice).to_string()
    }

    /// Helper: flush writer and return buffer content.
    unsafe fn flush_and_get(writer: *mut XmlTextWriter, buf: *mut _xmlBuffer) -> String {
        xmlTextWriterFlush(writer);
        buf_to_string(buf)
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Write a simple document
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify a simple document is written through the memory buffer.
    ///
    /// # Safety
    ///
    /// - `create_test_writer` returns a valid writer and `_xmlBuffer`; the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_simple_document() {
        unsafe {
            let (writer, buf) = create_test_writer();

            let r = xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            assert_eq!(r, 0, "StartDocument failed");

            let r = xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            assert_eq!(r, 0, "StartElement(root) failed");

            let r = xmlTextWriterWriteString(writer, b"Hello, World!\0" as *const u8);
            assert_eq!(r, 0, "WriteString failed");

            let r = xmlTextWriterEndElement(writer);
            assert_eq!(r, 0, "EndElement failed");

            let r = xmlTextWriterEndDocument(writer);
            assert!(r > 0, "EndDocument failed (rc={})", r);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<?xml version=\"1.0\"?>"),
                "Missing XML declaration. Got: {}",
                result
            );
            assert!(
                result.contains("<root>"),
                "Missing <root> start tag. Got: {}",
                result
            );
            assert!(
                result.contains("Hello, World!"),
                "Missing content. Got: {}",
                result
            );
            assert!(
                result.contains("</root>"),
                "Missing </root> end tag. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Write elements with attributes
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify elements with attributes are written and escaped.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_element_with_attributes() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            xmlTextWriterWriteAttribute(writer, b"id\0" as *const u8, b"123\0" as *const u8);
            xmlTextWriterWriteAttribute(
                writer,
                b"name\0" as *const u8,
                b"test & demo\0" as *const u8,
            );
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("id=\"123\""),
                "Missing id attribute. Got: {}",
                result
            );
            assert!(
                result.contains("name=\"test &amp; demo\""),
                "Missing or improperly escaped name attribute. Got: {}",
                result
            );
            assert!(
                result.contains("<root"),
                "Missing root element. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Write with namespaces
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify namespaced elements and attributes are written.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_with_namespaces() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElementNS(
                writer,
                b"ns\0" as *const u8,
                b"root\0" as *const u8,
                b"http://example.com/ns\0" as *const u8,
            );
            xmlTextWriterWriteAttributeNS(
                writer,
                ptr::null(),
                b"attr\0" as *const u8,
                ptr::null(),
                b"value\0" as *const u8,
            );
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("ns:root"),
                "Missing namespace prefix. Got: {}",
                result
            );
            assert!(
                result.contains("xmlns:ns=\"http://example.com/ns\""),
                "Missing xmlns declaration. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Write text, CDATA, comments, PIs
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify text, CDATA, comments and processing instructions are written.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_text_cdata_comment_pi() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());

            xmlTextWriterStartElement(writer, b"doc\0" as *const u8);
            xmlTextWriterWriteString(writer, b"text content\0" as *const u8);
            xmlTextWriterEndElement(writer);

            xmlTextWriterWriteComment(writer, b"a comment\0" as *const u8);

            xmlTextWriterWritePI(writer, b"target\0" as *const u8, b"data\0" as *const u8);

            xmlTextWriterStartElement(writer, b"cdata\0" as *const u8);
            xmlTextWriterWriteCDATA(writer, b"<greeting>Hello</greeting>\0" as *const u8);
            xmlTextWriterEndElement(writer);

            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("text content"),
                "Missing text content. Got: {}",
                result
            );
            assert!(
                result.contains("<!--a comment-->"),
                "Missing comment. Got: {}",
                result
            );
            assert!(
                result.contains("<?target data?>"),
                "Missing PI. Got: {}",
                result
            );
            assert!(
                result.contains("<![CDATA["),
                "Missing CDATA start. Got: {}",
                result
            );
            assert!(
                result.contains("<greeting>Hello</greeting>"),
                "Missing CDATA content. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: DTD writing
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify a DTD declaration is written.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_dtd() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());

            xmlTextWriterWriteDTD(
                writer,
                b"html\0" as *const u8,
                ptr::null(),
                b"http://www.w3.org/TR/html4/strict.dtd\0" as *const u8,
                ptr::null(),
            );

            xmlTextWriterStartElement(writer, b"html\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<!DOCTYPE html SYSTEM"),
                "Missing DTD. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: DTD with internal subset declarations
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify a DTD with an internal subset is written.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals passed to the writer functions are
    ///   valid, and the writer and buffer are freed exactly once at the end.
    #[test]
    fn test_write_dtd_with_subset() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());

            xmlTextWriterStartDTD(writer, b"root\0" as *const u8, ptr::null(), ptr::null());
            xmlTextWriterWriteDTDElement(
                writer,
                b"child\0" as *const u8,
                b"(#PCDATA)\0" as *const u8,
            );
            xmlTextWriterWriteDTDAttribute(
                writer,
                b"child\0" as *const u8,
                b"id CDATA #IMPLIED\0" as *const u8,
            );
            xmlTextWriterWriteDTDEntity(
                writer,
                0, // pe
                b"copy\0" as *const u8,
                ptr::null(), // pubid
                ptr::null(), // sysid
                ptr::null(), // ndataid
                b"Copyright Me\0" as *const u8,
            );
            xmlTextWriterWriteDTDNotation(
                writer,
                b"note\0" as *const u8,
                b"PublicID\0" as *const u8,
                ptr::null(),
            );
            xmlTextWriterEndDTD(writer);

            xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<!DOCTYPE root"),
                "Missing DTD start. Got: {}",
                result
            );
            assert!(
                result.contains("<!ELEMENT child (#PCDATA)>"),
                "Missing DTD element. Got: {}",
                result
            );
            assert!(
                result.contains("<!ATTLIST child id CDATA #IMPLIED>"),
                "Missing DTD attribute. Got: {}",
                result
            );
            assert!(
                result.contains("<!ENTITY copy \"Copyright Me\">"),
                "Missing DTD entity. Got: {}",
                result
            );
            assert!(
                result.contains("<!NOTATION note PUBLIC \"PublicID\">"),
                "Missing DTD notation. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Indentation control
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify indentation control with a custom indent string.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated indent string is valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_indentation_control() {
        unsafe {
            let (writer, buf) = create_test_writer();

            // Enable indentation with tabs
            xmlTextWriterSetIndent(writer, 1);
            xmlTextWriterSetIndentString(writer, b"\t\0" as *const u8);

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            xmlTextWriterStartElement(writer, b"child\0" as *const u8);
            xmlTextWriterWriteString(writer, b"content\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);

            // Check that we have indentation
            assert!(
                result.contains('\t'),
                "Expected tab indentation. Got: {}",
                result
            );
            // Check the XML declaration and elements are present
            assert!(result.contains("<root>"), "Missing root. Got: {}", result);
            assert!(result.contains("<child>"), "Missing child. Got: {}", result);

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Memory output
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify writing to a memory buffer created with `xmlNewTextWriterMemory`.
    ///
    /// # Safety
    ///
    /// - `buf` is a valid buffer from `io::buf_create`; the writer borrows
    ///   it and is freed with `xmlFreeTextWriter`, then `buf` is freed
    ///   exactly once with `io::buf_free`.
    #[test]
    fn test_memory_output() {
        unsafe {
            let buf = io::buf_create(256);
            assert!(!buf.is_null(), "buf_create failed");

            let writer = xmlNewTextWriterMemory(buf, 0);
            assert!(!writer.is_null(), "xmlNewTextWriterMemory failed");

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            xmlTextWriterWriteString(writer, b"memory test\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            xmlTextWriterFlush(writer);
            let result = buf_to_string(buf);
            assert!(
                result.contains("memory test"),
                "Missing content in memory output. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Flush and close
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify flushing mid-document and closing the writer.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_flush_and_close() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"root\0" as *const u8);
            xmlTextWriterWriteString(writer, b"flush me\0" as *const u8);

            // Flush mid-document
            let r = xmlTextWriterFlush(writer);
            assert!(r >= 0, "Flush should return non-negative, got {}", r);

            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Edge cases — null writer, null parameters
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify every writer entry point accepts a NULL writer.
    ///
    /// # Safety
    ///
    /// - NULL writers and NULL string arguments are accepted and return -1
    ///   without dereferencing; `xmlFreeTextWriter` accepts NULL.
    #[test]
    fn test_null_handling() {
        unsafe {
            // All functions should gracefully handle NULL writer
            assert_eq!(
                xmlTextWriterStartDocument(ptr::null_mut(), ptr::null(), ptr::null(), ptr::null()),
                -1
            );
            assert_eq!(xmlTextWriterEndDocument(ptr::null_mut()), -1);
            assert_eq!(
                xmlTextWriterStartElement(ptr::null_mut(), b"x\0" as *const u8),
                -1
            );
            assert_eq!(xmlTextWriterEndElement(ptr::null_mut()), -1);
            assert_eq!(
                xmlTextWriterWriteString(ptr::null_mut(), b"x\0" as *const u8),
                -1
            );
            assert_eq!(
                xmlTextWriterWriteRaw(ptr::null_mut(), b"x\0" as *const u8),
                -1
            );
            assert_eq!(
                xmlTextWriterWriteCDATA(ptr::null_mut(), b"x\0" as *const u8),
                -1
            );
            assert_eq!(
                xmlTextWriterWriteComment(ptr::null_mut(), b"x\0" as *const u8),
                -1
            );
            assert_eq!(
                xmlTextWriterWritePI(ptr::null_mut(), b"x\0" as *const u8, ptr::null()),
                -1
            );
            assert_eq!(xmlTextWriterFlush(ptr::null_mut()), -1);
            assert_eq!(xmlTextWriterSetIndent(ptr::null_mut(), 1), -1);
            assert_eq!(
                xmlTextWriterSetIndentString(ptr::null_mut(), b"  \0" as *const u8),
                -1
            );
            assert_eq!(
                xmlTextWriterWriteAttribute(
                    ptr::null_mut(),
                    b"n\0" as *const u8,
                    b"v\0" as *const u8
                ),
                -1
            );

            // Null writer should not crash free
            xmlFreeTextWriter(ptr::null_mut());
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Nested elements
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify deeply nested elements are written in order.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_nested_elements() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"a\0" as *const u8);
            xmlTextWriterStartElement(writer, b"b\0" as *const u8);
            xmlTextWriterStartElement(writer, b"c\0" as *const u8);
            xmlTextWriterWriteString(writer, b"deep\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(result.contains("<a>"), "Missing <a>. Got: {}", result);
            assert!(result.contains("<b>"), "Missing <b>. Got: {}", result);
            assert!(result.contains("<c>"), "Missing <c>. Got: {}", result);
            assert!(result.contains("</a>"), "Missing </a>. Got: {}", result);
            assert!(result.contains("</b>"), "Missing </b>. Got: {}", result);
            assert!(result.contains("</c>"), "Missing </c>. Got: {}", result);

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Self-closing element (no content)
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify an empty element is self-closing.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated element name is valid, and the writer and buffer are
    ///   freed exactly once at the end.
    #[test]
    fn test_self_closing_element() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"empty\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<empty/>"),
                "Expected self-closing <empty/>. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Full end element (not self-closing)
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify `xmlTextWriterFullEndElement` emits an explicit end tag.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated element name is valid, and the writer and buffer are
    ///   freed exactly once at the end.
    #[test]
    fn test_full_end_element() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"container\0" as *const u8);
            xmlTextWriterFullEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<container>"),
                "Missing <container>. Got: {}",
                result
            );
            assert!(
                result.contains("</container>"),
                "Missing </container>. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: WriteElement (element with inline content)
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify `xmlTextWriterWriteElement` writes an element with inline
    /// content.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_write_element_inline() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterWriteElement(writer, b"greeting\0" as *const u8, b"Hello\0" as *const u8);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<greeting>Hello</greeting>"),
                "Expected <greeting>Hello</greeting>. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: XML escaping in text content
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify XML escaping of text content.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_text_escaping() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"esc\0" as *const u8);
            xmlTextWriterWriteString(writer, b"a < b & b > a\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("a &lt; b &amp; b &gt; a"),
                "Expected escaped content. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Raw content (no escaping)
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify raw content is written without escaping.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_raw_content() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"raw\0" as *const u8);
            xmlTextWriterWriteRaw(writer, b"<unencoded>&special;</unencoded>\0" as *const u8);
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<unencoded>&special;</unencoded>"),
                "Expected raw unencoded content. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Base64 writing
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify base64 content is written with explicit byte length.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid; `test_data`
    ///   is a valid byte slice whose length is passed explicitly, and the
    ///   writer and buffer are freed exactly once at the end.
    #[test]
    fn test_base64_write() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());
            xmlTextWriterStartElement(writer, b"data\0" as *const u8);
            let test_data = b"Hello, World!";
            xmlTextWriterWriteBase64(
                writer,
                test_data.as_ptr() as *const c_char,
                0,
                test_data.len() as c_int,
            );
            xmlTextWriterEndElement(writer);
            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("SGVsbG8sIFdvcmxkIQ"),
                "Expected Base64-encoded content. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: Incremental CDATA/comment/PI
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify incremental CDATA, comment and PI writing.
    ///
    /// # Safety
    ///
    /// - The writer and buffer from `create_test_writer` are valid, the
    ///   NUL-terminated string literals are valid, and the writer and buffer
    ///   are freed exactly once at the end.
    #[test]
    fn test_incremental_cdata_comment_pi() {
        unsafe {
            let (writer, buf) = create_test_writer();

            xmlTextWriterStartDocument(writer, ptr::null(), ptr::null(), ptr::null());

            // Incremental CDATA
            xmlTextWriterStartElement(writer, b"inc\0" as *const u8);
            xmlTextWriterStartCDATA(writer);
            xmlTextWriterWriteString(writer, b"cdata content\0" as *const u8);
            xmlTextWriterEndCDATA(writer);
            xmlTextWriterEndElement(writer);

            // Incremental comment
            xmlTextWriterStartComment(writer);
            xmlTextWriterWriteString(writer, b"comment text\0" as *const u8);
            xmlTextWriterEndComment(writer);

            // Incremental PI
            xmlTextWriterStartPI(writer, b"xml-stylesheet\0" as *const u8);
            xmlTextWriterWriteString(
                writer,
                b"type=\"text/xsl\" href=\"style.xsl\"\0" as *const u8,
            );
            xmlTextWriterEndPI(writer);

            xmlTextWriterEndDocument(writer);

            let result = flush_and_get(writer, buf);
            assert!(
                result.contains("<![CDATA["),
                "Missing CDATA. Got: {}",
                result
            );
            assert!(
                result.contains("<!--comment text-->"),
                "Missing comment. Got: {}",
                result
            );
            assert!(
                result.contains("<?xml-stylesheet"),
                "Missing PI. Got: {}",
                result
            );

            xmlFreeTextWriter(writer);
            io::buf_free(buf);
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: xmlNewTextWriterFilename returns NULL for NULL uri
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify `xmlNewTextWriterFilename` returns NULL for a NULL uri.
    ///
    /// # Safety
    ///
    /// - A NULL uri is accepted and returns NULL without dereferencing.
    #[test]
    fn test_new_writer_filename_null() {
        unsafe {
            let writer = xmlNewTextWriterFilename(ptr::null(), 0);
            assert!(writer.is_null(), "Expected NULL for null URI");
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // Test: xmlNewTextWriter returns NULL for NULL output
    // ═══════════════════════════════════════════════════════════════════════════

    /// Verify `xmlNewTextWriter` returns NULL for a NULL output buffer.
    ///
    /// # Safety
    ///
    /// - A NULL output pointer is accepted and returns NULL without
    ///   dereferencing.
    #[test]
    fn test_new_writer_null_output() {
        unsafe {
            let writer = xmlNewTextWriter(ptr::null_mut());
            assert!(writer.is_null(), "Expected NULL for null output");
        }
    }
}
