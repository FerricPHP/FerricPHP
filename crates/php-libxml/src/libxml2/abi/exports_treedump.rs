// Derived from libxml2 2.15.3 tree.c, valid.c, debugXML.c, xmlsave.c and entities.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_treedump.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! exports_treedump — copy/dump/serialize/debug/nodelist C ABI family (§11.1-I).
//!
//! Fills the copy / dump / serialize / debug / node-list closure of the
//! `tree.h`, `valid.h`, `entities.h`, `parserInternals.h` and `debugXML.h`
//! C ABI, with exact upstream signatures:
//!
//! - tree.h: `xmlAttrSerializeTxtContent`, `xmlCopyDtd`, `xmlCopyNamespace`,
//!   `xmlCopyNamespaceList`, `xmlCopyNodeList`, `xmlCopyProp`,
//!   `xmlCopyPropList`, `xmlDocCopyNode`, `xmlDocCopyNodeList`,
//!   `xmlDocDumpFormatMemoryEnc`, `xmlDocDumpMemoryEnc`, `xmlDocFormatDump`,
//!   `xmlElemDump`, `xmlNodeDumpOutput`, `xmlNodeListGetRawString`,
//!   `xmlNodeListGetString`, `xmlStringGetNodeList`
//! - parserInternals.h: `xmlCopyChar`, `xmlCopyCharMultiByte`
//! - valid.h: `xmlCopyAttributeTable`, `xmlCopyDocElementContent`,
//!   `xmlCopyElementTable`, `xmlCopyEnumeration`, `xmlCopyNotationTable`,
//!   `xmlDumpAttributeDecl`, `xmlDumpAttributeTable`, `xmlDumpElementDecl`,
//!   `xmlDumpElementTable`, `xmlDumpNotationDecl`, `xmlDumpNotationTable`
//! - entities.h: `xmlCopyEntitiesTable`, `xmlDumpEntitiesTable`,
//!   `xmlDumpEntityDecl`
//! - debugXML.h: `xmlDebugCheckDocument`, `xmlDebugDumpDTD`,
//!   `xmlDebugDumpEntities`
//!
//! Semantics follow archaeology/libxml2-git (tree.c, valid.c, entities.c,
//! xmlsave.c, debugXML.c, parserInternals.c).
//!
//! `xmlStringLenGetNodeList` is already exported by the string workstream
//! (`src/abi/exports_string.rs`) and is deliberately NOT re-exported here.
//! `xmlCopyNode` is exported by `src/abi/exports_xml2.rs` (same internal
//! `xmlCopyNodeList` is the copy-list member of this family.
//!
//! # Upstream contract
//!
//! Parity target is upstream `debugXML.c`, `tree.c`, `valid.c`, `entities.c`,
//! `xmlsave.c` and `parserInternals.c` (libxml2 2.15.3) with the `tree.h`/
//! `valid.h`/`entities.h`/`debugXML.h` signatures; R-000164 (11.1-N) exercised
//! the copy/dump paths in the TREE-001 structural probe.
//!
//! # Conceptual behavior
//!
//! This module implements the copy/dump/serialize/debug/node-list family:
//! node/prop/namespace/Dtd/table copy functions, `xmlNodeDumpOutput` and the
//! doc dump helpers, `xmlAttrSerializeTxtContent`, the node-list string
//! conversions (`xmlNodeListGetString`/`RawString`, `xmlStringGetNodeList`),
//! and the `xmlDebug*` dump entry points.
//!
//! # Ownership & safety invariants
//!
//! Copy functions return fresh caller-owned objects (freed with the matching
//! free function — `xmlFreeNodeList` for `xmlCopyNodeList`, `xmlFreeProp` for
//! `xmlCopyProp`, `xmlFreeDtd` for `xmlCopyDtd`); `xmlNodeListGetString`
//! returns an xml-allocator string the caller frees with `xmlFree`;
//! `xmlCopyChar`/`xmlCopyCharMultiByte` write into caller-provided buffers.
//!
//! # Historical quirks & epochs
//!
//! E-004 (SEMANTIC_EPOCHS): `--debug --noent` dumps changed in 2.13.0 (commit
//! `8d04f0ee`, 2024-03-11, tree text-node refactor) from `TEXT` to
//! `TEXT compact` — the debug-dump formatting this module feeds. R-000164:
//! copy_node parent/last/line handling was aligned with upstream (line
//! preserved only for elements, text copies keep line 0).
//!
//! # Deliberate oddities
//!
//! `xmlStringLenGetNodeList` is deliberately not re-exported here (it lives in
//! exports_string — single owner per symbol); `xmlCopyNode` is exported from
//! exports_xml2 with the same internal helper, so this module only carries the
//! list member.
//!
//! # Proving courts
//!
//! The TREE-STRUCTURE court family (TREE-001 byte-identical) plus the
//! C14N/CLI-XMLLINT debug-dump cases and DSO-LOADER/HEADER-COMPILE cover this
//! module; the copy/dump unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to implement the copy functions with shallow
//! pointer copies — upstream copies deep (children, namespaces, properties),
//! and R-000164s TREE-001 probe fingerprint would diverge (the copy_node
//! parent/last/line defects were exactly that class). Another shortcut, skipping
//! the `TEXT compact` threshold in dumps, would fail the E-004 epoch comparison
//! against the 2.13+ oracle.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]
#![allow(unused_variables)]
#![allow(private_interfaces)]
#![allow(unused_assignments)]
#![allow(unused_unsafe)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-TREEDUMP-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use core::ptr;
use std::mem::size_of;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl, xmlMallocZero};
use crate::libxml2::abi::exports_tree::new_reconciled_ns;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::xmlEntityType::*;
use crate::libxml2::xml::io;
use crate::libxml2::xml::string::{xml_strdup, xml_strlen, xml_strndup};
use crate::libxml2::xml::tree::{
    copy_node, free_node_list, get_doc_entity, new_ns, new_text, node_get_content, search_ns,
    serialize_node_opts_xhtml, xml_is_xhtml,
};

// The FILE* is opaque at the ABI boundary and is passed as *mut c_void; the
// `stdout` data symbol is used by the debug dumpers' NULL-output fallback
// (upstream `if (output == NULL) output = stdout;`).
extern "C" {
}

// ═══════════════════════════════════════════════════════════════════════════════
// Shared internal helpers
// ═══════════════════════════════════════════════════════════════════════════════

/// Entity flags (include/private/entities.h).
const XML_ENT_PARSED: c_int = 1 << 0;
const XML_ENT_EXPANDING: c_int = 1 << 3;


/// Escape flags (include/private/io.h).
const XML_ESCAPE_ATTR: c_int = 1 << 0;
const XML_ESCAPE_NON_ASCII: c_int = 1 << 1;
const XML_ESCAPE_HTML: c_int = 1 << 2;
const XML_ESCAPE_QUOT: c_int = 1 << 3;


/// Upstream `xmlGetUTF8Char` (xmlstring.c): decode the UTF-8 character
/// starting at `utf`; sets `*len` to the number of bytes consumed and
/// returns the code point, or -1 (with `*len = 0`) on error.
///
/// # SAFETY
///
/// - `utf` must point to at least `*len` readable bytes.
unsafe fn get_utf8_char(utf: *const xmlChar, len: *mut c_int) -> c_int {
    if utf.is_null() || len.is_null() || unsafe { *len } < 1 {
        return -1;
    }
    unsafe {
        let u0 = *utf;
        if u0 < 0x80 {
            *len = 1;
            return u0 as c_int;
        }
        if *len < 2 {
            return -1;
        }
        if (u0 & 0xE0) == 0xC0 {
            let u1 = *utf.add(1);
            if (u1 & 0xC0) != 0x80 {
                return -1;
            }
            if (u0 & 0x1F) < 2 {
                return -1;
            }
            *len = 2;
            return (((u0 & 0x1F) as c_int) << 6) | ((u1 & 0x3F) as c_int);
        }
        if *len < 3 {
            return -1;
        }
        if (u0 & 0xF0) == 0xE0 {
            let u1 = *utf.add(1);
            let u2 = *utf.add(2);
            if (u1 & 0xC0) != 0x80 || (u2 & 0xC0) != 0x80 {
                return -1;
            }
            if (u0 & 0x0F) == 0 && (u1 & 0x20) == 0 {
                return -1;
            }
            *len = 3;
            return (((u0 & 0x0F) as c_int) << 12)
                | (((u1 & 0x3F) as c_int) << 6)
                | ((u2 & 0x3F) as c_int);
        }
        if *len < 4 {
            return -1;
        }
        if (u0 & 0xF8) == 0xF0 {
            let u1 = *utf.add(1);
            let u2 = *utf.add(2);
            let u3 = *utf.add(3);
            if (u1 & 0xC0) != 0x80 || (u2 & 0xC0) != 0x80 || (u3 & 0xC0) != 0x80 {
                return -1;
            }
            if (u0 & 0x07) == 0 && (u1 & 0x30) == 0 {
                return -1;
            }
            *len = 4;
            return (((u0 & 0x07) as c_int) << 18)
                | (((u1 & 0x3F) as c_int) << 12)
                | (((u2 & 0x3F) as c_int) << 6)
                | ((u3 & 0x3F) as c_int);
        }
    }
    -1
}

/// Upstream `xmlNewDocText` (tree.c): a text node associated with `doc`
/// (NULL allowed). Names are heap-allocated copies throughout this crate.
///
/// # SAFETY
///
/// - `doc` must be a valid `xmlDoc*` or NULL.
/// - `content` must be a valid NUL-terminated string or NULL.
unsafe fn new_doc_text(doc: *const _xmlDoc, content: *const xmlChar) -> *mut _xmlNode {
    if !doc.is_null() {
        let t = unsafe { (*doc).type_ };
        if t != XML_DOCUMENT_NODE as c_int && t != XML_HTML_DOCUMENT_NODE as c_int {
            return ptr::null_mut();
        }
    }
    let node = new_text(content);
    if node.is_null() {
        return ptr::null_mut();
    }
    if !doc.is_null() {
        unsafe { (*node).doc = doc as *mut _xmlDoc };
    }
    node
}

/// Upstream `xmlNewEntityReference` (tree.c): an `XML_ENTITY_REF_NODE`
/// carrying the entity's name.
///
/// # SAFETY
///
/// - `doc` must be a valid `xmlDoc*` or NULL.
/// - `name` must be a valid NUL-terminated string.
unsafe fn new_entity_ref(doc: *const _xmlDoc, name: *const xmlChar) -> *mut _xmlNode {
    if name.is_null() {
        return ptr::null_mut();
    }
    if !doc.is_null() {
        let t = unsafe { (*doc).type_ };
        if t != XML_DOCUMENT_NODE as c_int && t != XML_HTML_DOCUMENT_NODE as c_int {
            return ptr::null_mut();
        }
    }
    let node = xmlMallocZero(size_of::<_xmlNode>()) as *mut _xmlNode;
    if node.is_null() {
        return ptr::null_mut();
    }
    let name_copy = xml_strdup(name);
    if name_copy.is_null() {
        xmlFreeImpl(node as *mut c_void);
        return ptr::null_mut();
    }
    unsafe {
        (*node).type_ = XML_ENTITY_REF_NODE as c_int;
        (*node).name = name_copy;
        if !doc.is_null() {
            (*node).doc = doc as *mut _xmlDoc;
        }
    }
    node
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlCopyChar / xmlCopyCharMultiByte (parserInternals.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Append the UTF-8 encoding of `val` to `out` (upstream parserInternals.c
/// `xmlCopyCharMultiByte`). Returns the number of xmlChar written, or 0 on
/// invalid input / out-of-range code point.
///
/// # SAFETY
///
/// - `out` must point to a buffer with room for at least 6 xmlChar.
pub unsafe fn xmlCopyCharMultiByte(mut out: *mut xmlChar, val: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if out.is_null() || val < 0 {
            return 0;
        }
        if val >= 0x80 {
            let savedout = out;
            let mut bits: c_int;
            if val < 0x800 {
                unsafe { *out = ((val >> 6) | 0xC0) as xmlChar };
                out = unsafe { out.add(1) };
                bits = 0;
            } else if val < 0x10000 {
                unsafe { *out = ((val >> 12) | 0xE0) as xmlChar };
                out = unsafe { out.add(1) };
                bits = 6;
            } else if val < 0x110000 {
                unsafe { *out = ((val >> 18) | 0xF0) as xmlChar };
                out = unsafe { out.add(1) };
                bits = 12;
            } else {
                return 0;
            }
            while bits >= 0 {
                unsafe {
                    *out = (((val >> bits) & 0x3F) | 0x80) as xmlChar;
                }
                out = unsafe { out.add(1) };
                bits -= 6;
            }
            return unsafe { out.offset_from(savedout) } as c_int;
        }
        unsafe { *out = val as xmlChar };
        1
    })
}


// ═══════════════════════════════════════════════════════════════════════════════
// Escaping (upstream xmlEscapeText, xmlIO.c + codegen/escape.inc)
// ═══════════════════════════════════════════════════════════════════════════════

/// Escape `str` with the upstream `xmlEscapeText` flag semantics
/// (xmlIO.c 2.15, codegen/escape.inc). Returns a heap-allocated
/// NUL-terminated string, or NULL on allocation failure.
///
/// Escape sets (byte → replacement):
/// - default: CR → `&#13;`, `&` → `&amp;`, `<` → `&lt;`, `>` → `&gt;`
/// - `XML_ESCAPE_QUOT`: default plus `"` → `&quot;`
/// - `XML_ESCAPE_ATTR`: tab → `&#9;`, LF → `&#10;`, CR → `&#13;`,
///   `"` → `&quot;`, `&` → `&amp;`, `<` → `&lt;`, `>` → `&gt;`
/// - `XML_ESCAPE_HTML` (with or without ATTR): only `&`/`<`/`>` (plus
///   `"` in ATTR mode)
/// - `XML_ESCAPE_NON_ASCII`: bytes ≥ 0x80 are decoded as UTF-8 and emitted
///   as `&#xHH;` character references (0xFFFD for invalid sequences).
///
/// # SAFETY
///
/// - `str` must be a valid NUL-terminated string.
unsafe fn escape_text_flags(str: *const xmlChar, flags: c_int) -> *mut xmlChar {
    if str.is_null() {
        return ptr::null_mut();
    }
    let mut out: Vec<u8> = Vec::with_capacity(64);
    let mut cur = str;
    unsafe {
        loop {
            if *cur == 0 {
                break;
            }
            let base = cur;
            let mut offset: c_int = -1;
            let mut c: u8 = 0;
            loop {
                c = *cur;
                if c == 0 {
                    // NUL terminates the scan; upstream tab[0] == 0
                    // selects an empty replacement.
                    offset = 0;
                    break;
                }
                if c < 0x80 {
                    offset = escape_tab_offset(c, flags);
                    if offset >= 0 {
                        break;
                    }
                } else if (flags & XML_ESCAPE_NON_ASCII) != 0 {
                    break;
                }
                cur = cur.add(1);
            }
            // Copy the unescaped run verbatim.
            let run_len = cur.offset_from(base) as usize;
            out.extend_from_slice(core::slice::from_raw_parts(base, run_len));
            if offset >= 0 {
                if c != 0 {
                    out.extend_from_slice(escape_replacement(offset));
                    cur = cur.add(1);
                }
            } else {
                // NON_ASCII: decode a UTF-8 sequence into a hex char ref.
                let mut len: c_int = 4;
                let mut val = get_utf8_char(cur, &mut len);
                if val < 0 {
                    val = 0xFFFD;
                    cur = cur.add(1);
                } else {
                    if val == 0xFFFE || val == 0xFFFF {
                        val = 0xFFFD;
                    }
                    cur = cur.add(len as usize);
                }
                let hex = format!("&#x{:X};", val as u32);
                out.extend_from_slice(hex.as_bytes());
            }
        }
    }
    out.push(0);
    let p = xmlMallocImpl(out.len()) as *mut xmlChar;
    if p.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        ptr::copy_nonoverlapping(out.as_ptr(), p, out.len());
    }
    p
}

/// Offset into the escape-content table for byte `c` under `flags`
/// (upstream codegen/escape.inc `xmlEscapeTab*`), or -1 when the byte is
/// emitted verbatim.
const fn escape_tab_offset(c: u8, flags: c_int) -> c_int {
    if (flags & XML_ESCAPE_HTML) != 0 {
        return match c {
            b'&' => 33,
            b'<' => 39,
            b'>' => 44,
            b'"' if (flags & XML_ESCAPE_ATTR) != 0 => 26,
            _ => -1,
        };
    }
    if (flags & XML_ESCAPE_QUOT) != 0 {
        return match c {
            b'\r' => 20,
            b'"' => 26,
            b'&' => 33,
            b'<' => 39,
            b'>' => 44,
            _ => -1,
        };
    }
    if (flags & XML_ESCAPE_ATTR) != 0 {
        return match c {
            b'\t' => 9,
            b'\n' => 14,
            b'\r' => 20,
            b'"' => 26,
            b'&' => 33,
            b'<' => 39,
            b'>' => 44,
            _ => -1,
        };
    }
    match c {
        b'\r' => 20,
        b'&' => 33,
        b'<' => 39,
        b'>' => 44,
        _ => -1,
    }
}

/// Replacement string for an escape-content offset (upstream
/// `xmlEscapeContent`).
const fn escape_replacement(offset: c_int) -> &'static [u8] {
    match offset {
        9 => b"&#9;",
        14 => b"&#10;",
        20 => b"&#13;",
        26 => b"&quot;",
        33 => b"&amp;",
        39 => b"&lt;",
        44 => b"&gt;",
        _ => b"",
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlNodeListGetString / xmlNodeListGetRawString (tree.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Port of upstream `xmlNodeListGetStringInternal` (tree.c).
///
/// `escape == 0` concatenates raw text content and substitutes entity
/// references with the referenced entity's content; `escape != 0` escapes
/// text with `flags` and keeps entity references as `&name;`.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
unsafe fn node_list_get_string_internal(
    node: *const _xmlNode,
    escape: c_int,
    flags: c_int,
) -> *mut xmlChar {
    if node.is_null() {
        // UPSTREAM-PARITY: c"" is a real NUL-terminated static (the b""
        // idiom would hand a dangling 0x1 pointer to xml_strdup).
        return xml_strdup(c"".as_ptr() as *const xmlChar);
    }
    unsafe {
        let n = &*node;
        if escape == 0
            && (n.type_ == XML_TEXT_NODE as c_int || n.type_ == XML_CDATA_SECTION_NODE as c_int)
            && n.next.is_null()
        {
            if n.content.is_null() {
                return xml_strdup(c"".as_ptr() as *const xmlChar);
            }
            return xml_strdup(n.content);
        }
    }

    let buf = io::buf_create(50);
    if buf.is_null() {
        return ptr::null_mut();
    }

    let mut cur = node;
    while !cur.is_null() {
        unsafe {
            let t = (*cur).type_;
            if t == XML_TEXT_NODE as c_int || t == XML_CDATA_SECTION_NODE as c_int {
                if !(*cur).content.is_null() {
                    if escape == 0 {
                        io::buf_cat(buf, (*cur).content);
                    } else {
                        let encoded = escape_text_flags((*cur).content, flags);
                        if encoded.is_null() {
                            io::buf_free(buf);
                            return ptr::null_mut();
                        }
                        io::buf_cat(buf, encoded);
                        xmlFreeImpl(encoded as *mut c_void);
                    }
                }
            } else if t == XML_ENTITY_REF_NODE as c_int {
                if escape == 0 {
                    let content = node_get_content(cur as *mut _xmlNode);
                    if !content.is_null() {
                        io::buf_cat(buf, content);
                        xmlFreeImpl(content as *mut c_void);
                    }
                } else {
                    io::buf_add(buf, b"&" as *const u8, 1);
                    if !(*cur).name.is_null() {
                        io::buf_cat(buf, (*cur).name);
                    }
                    io::buf_add(buf, b";" as *const u8, 1);
                }
            }
            cur = (*cur).next;
        }
    }

    let content = io::buf_content(buf);
    let len = io::buf_length(buf);
    let ret = if !content.is_null() && len > 0 {
        xml_strdup(content)
    } else {
        xml_strdup(c"".as_ptr() as *const xmlChar)
    };
    io::buf_free(buf);
    ret
}

/// Serialize the children of an attribute into a string.
///
/// If `inLine` is true, entity references are substituted; otherwise
/// entity references are kept and special characters are escaped
/// (upstream tree.c `xmlNodeListGetString`).
///
/// # SAFETY
///
/// - `doc` must be a valid `xmlDoc*` or NULL.
/// - `list` must be a valid node pointer or NULL.
pub unsafe fn xmlNodeListGetString(
    doc: *mut _xmlDoc,
    list: *const _xmlNode,
    inLine: c_int,
) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        let mut flags: c_int = 0;
        let mut escape: c_int = 0;

        /* backward compatibility */
        if list.is_null() {
            return ptr::null_mut();
        }
        // libxml2 2.9.14's xmlNodeListGetString(doc, list, 1), through the
        // crate's port.
        if inLine != 0 {
            return unsafe { crate::libxml2::abi::port_bridge::node_list_get_string_inline(list) };
        }

        if inLine == 0 {
            escape = 1;
            if !doc.is_null() && (*doc).type_ == XML_HTML_DOCUMENT_NODE as c_int {
                flags |= XML_ESCAPE_HTML;
            } else if doc.is_null() || (*doc).encoding.is_null() {
                flags |= XML_ESCAPE_NON_ASCII;
            }
            if !list.is_null() {
                let parent = unsafe { (*list).parent };
                if !parent.is_null() && (*parent).type_ == XML_ATTRIBUTE_NODE as c_int {
                    flags |= XML_ESCAPE_ATTR;
                }
            }
        }

        node_list_get_string_internal(list, escape, flags)
    })
}


// ═══════════════════════════════════════════════════════════════════════════════
// xmlStringGetNodeList (tree.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Port of upstream `xmlNodeParseAttValue` (tree.c): parse an attribute
/// value into a list of text nodes and entity reference nodes. `attr` is
/// the entity whose `children`/`last` receive the parsed list during
/// recursive entity content parsing (NULL for the top-level call). The
/// node list is returned through `list_ptr` (may be NULL); returns 0 on
/// success, -1 on allocation failure.
///
/// # SAFETY
///
/// - `doc` must be a valid `xmlDoc*` or NULL.
/// - `value` must be a valid NUL-terminated string of at least `len` bytes
///   or NULL.
/// - `list_ptr` must be a valid `xmlNode**` or NULL.
unsafe fn node_parse_att_value(
    doc: *const _xmlDoc,
    attr: *mut _xmlNode,
    value: *const xmlChar,
    len: usize,
    list_ptr: *mut *mut _xmlNode,
) -> c_int {
    let mut head: *mut _xmlNode = ptr::null_mut();
    let mut last: *mut _xmlNode = ptr::null_mut();

    if !list_ptr.is_null() {
        unsafe { *list_ptr = ptr::null_mut() };
    }

    if value.is_null() || unsafe { *value } == 0 {
        return 0;
    }

    let mut buf: Vec<u8> = Vec::new();
    let mut cur = value;
    let mut q = cur;
    let mut remaining = len;

    'scan: loop {
        if remaining == 0 || unsafe { *cur } == 0 {
            break 'scan;
        }
        if unsafe { *cur } == b'&' {
            let mut charval: u32 = 0;

            /* Save the current text. */
            if cur != q {
                unsafe {
                    buf.extend_from_slice(core::slice::from_raw_parts(
                        q,
                        cur.offset_from(q) as usize,
                    ));
                }
            }

            if remaining > 2 && unsafe { *cur.add(1) } == b'#' && unsafe { *cur.add(2) } == b'x' {
                /* hex character reference */
                let mut tmp: u8 = 0;
                unsafe {
                    cur = cur.add(3);
                }
                remaining -= 3;
                loop {
                    if remaining == 0 {
                        break;
                    }
                    tmp = unsafe { *cur };
                    if tmp == b';' {
                        break;
                    }
                    let digit: u32 = match tmp {
                        b'0'..=b'9' => (tmp - b'0') as u32,
                        b'a'..=b'f' => (tmp - b'a' + 10) as u32,
                        b'A'..=b'F' => (tmp - b'A' + 10) as u32,
                        _ => {
                            charval = 0;
                            break;
                        }
                    };
                    charval = charval.wrapping_mul(16).wrapping_add(digit);
                    if charval > 0x110000 {
                        charval = 0x110000;
                    }
                    unsafe {
                        cur = cur.add(1);
                    }
                    remaining -= 1;
                }
                if tmp == b';' {
                    unsafe {
                        cur = cur.add(1);
                    }
                    remaining -= 1;
                }
                q = cur;
            } else if remaining > 1 && unsafe { *cur.add(1) } == b'#' {
                /* decimal character reference */
                let mut tmp: u8 = 0;
                unsafe {
                    cur = cur.add(2);
                }
                remaining -= 2;
                loop {
                    if remaining == 0 {
                        break;
                    }
                    tmp = unsafe { *cur };
                    if tmp == b';' {
                        break;
                    }
                    if !tmp.is_ascii_digit() {
                        charval = 0;
                        break;
                    }
                    charval = charval.wrapping_mul(10).wrapping_add((tmp - b'0') as u32);
                    if charval > 0x110000 {
                        charval = 0x110000;
                    }
                    unsafe {
                        cur = cur.add(1);
                    }
                    remaining -= 1;
                }
                if tmp == b';' {
                    unsafe {
                        cur = cur.add(1);
                    }
                    remaining -= 1;
                }
                q = cur;
            } else {
                /* read the entity name */
                unsafe {
                    cur = cur.add(1);
                }
                remaining -= 1;
                q = cur;
                while remaining > 0 && unsafe { *cur } != 0 && unsafe { *cur } != b';' {
                    unsafe {
                        cur = cur.add(1);
                    }
                    remaining -= 1;
                }
                if remaining == 0 || unsafe { *cur } == 0 {
                    break 'scan;
                }
                if cur != q {
                    let name = unsafe { xml_strndup(q, cur.offset_from(q) as usize) };
                    if name.is_null() {
                        free_node_list(head);
                        return -1;
                    }
                    let ent = get_doc_entity(doc, name);
                    if !ent.is_null() && (*ent).etype == XML_INTERNAL_PREDEFINED_ENTITY as c_int {
                        /* predefined entities don't generate nodes */
                        let content = (*ent).content;
                        let clen = xml_strlen(content);
                        unsafe {
                            buf.extend_from_slice(core::slice::from_raw_parts(content, clen));
                        }
                    } else if ent.is_null() || ((*ent).flags & XML_ENT_EXPANDING) == 0 {
                        /* flush the buffer so far */
                        if !buf.is_empty() {
                            buf.push(0); /* NUL-terminate for the text-node dup */
                            let node = new_doc_text(doc, buf.as_ptr() as *const xmlChar);
                            buf.pop();
                            if node.is_null() {
                                xmlFreeImpl(name as *mut c_void);
                                free_node_list(head);
                                return -1;
                            }
                            (*node).parent = attr;
                            if last.is_null() {
                                head = node;
                            } else {
                                (*last).next = node;
                                (*node).prev = last;
                            }
                            last = node;
                            buf.clear();
                        }

                        /* parse the entity content if not parsed yet */
                        if !ent.is_null()
                            && ((*ent).flags & XML_ENT_PARSED) == 0
                            && !(*ent).content.is_null()
                        {
                            (*ent).flags |= XML_ENT_EXPANDING;
                            let res = node_parse_att_value(
                                doc,
                                ent as *mut _xmlNode,
                                (*ent).content,
                                usize::MAX,
                                ptr::null_mut(),
                            );
                            (*ent).flags &= !XML_ENT_EXPANDING;
                            if res < 0 {
                                xmlFreeImpl(name as *mut c_void);
                                free_node_list(head);
                                return -1;
                            }
                            (*ent).flags |= XML_ENT_PARSED;
                        }

                        /* create a new REFERENCE_REF node */
                        let node = new_entity_ref(doc, name);
                        if node.is_null() {
                            xmlFreeImpl(name as *mut c_void);
                            free_node_list(head);
                            return -1;
                        }
                        (*node).parent = attr;
                        (*node).last = ent as *mut _xmlNode;
                        if !ent.is_null() {
                            (*node).children = ent as *mut _xmlNode;
                            (*node).content = (*ent).content;
                        }
                        if last.is_null() {
                            head = node;
                        } else {
                            (*last).next = node;
                            (*node).prev = last;
                        }
                        last = node;
                    }
                    xmlFreeImpl(name as *mut c_void);
                }
                unsafe {
                    cur = cur.add(1);
                }
                remaining -= 1;
                q = cur;
            }
            if charval != 0 {
                if charval >= 0x110000 {
                    charval = 0xFFFD; /* replacement character */
                }
                let mut buffer = [0u8; 10];
                let l = xmlCopyCharMultiByte(buffer.as_mut_ptr(), charval as c_int);
                buf.extend_from_slice(&buffer[..l as usize]);
            }
        } else {
            unsafe {
                cur = cur.add(1);
            }
            remaining -= 1;
        }
    }

    /* handle the last piece of text */
    if cur != q {
        unsafe {
            buf.extend_from_slice(core::slice::from_raw_parts(q, cur.offset_from(q) as usize));
        }
    }

    if !buf.is_empty() {
        buf.push(0); /* NUL-terminate for the text-node dup */
        let node = new_doc_text(doc, buf.as_ptr() as *const xmlChar);
        buf.pop();
        if node.is_null() {
            free_node_list(head);
            return -1;
        }
        (*node).parent = attr;
        if last.is_null() {
            head = node;
        } else {
            (*last).next = node;
            (*node).prev = last;
        }
        last = node;
    } else if head.is_null() {
        head = new_doc_text(doc, c"".as_ptr() as *const xmlChar);
        if head.is_null() {
            return -1;
        }
        (*head).parent = attr;
        last = head;
    }

    if !attr.is_null() {
        (*attr).children = head;
        (*attr).last = last;
    }
    if !list_ptr.is_null() {
        unsafe { *list_ptr = head };
    }
    0
}

/// Build a node list (text and entity reference nodes) from an attribute
/// value (upstream tree.c `xmlStringGetNodeList`). Predefined entity
/// references are expanded into text; other declared entities produce
/// entity reference nodes; undeclared references produce entity reference
/// nodes without content.
///
/// Returns the head of the linked list, or NULL for a NULL/empty value or
/// on allocation failure.
///
/// # SAFETY
///
/// - `doc` must be a valid `xmlDoc*` or NULL.
/// - `value` must be a valid NUL-terminated string or NULL.
pub unsafe fn xmlStringGetNodeList(
    doc: *const _xmlDoc,
    value: *const xmlChar,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| {
        let mut ret: *mut _xmlNode = ptr::null_mut();
        unsafe {
            node_parse_att_value(doc, ptr::null_mut(), value, usize::MAX, &mut ret);
        }
        ret
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Copy operations (tree.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Set the document pointer of a subtree (upstream tree.c `xmlSetTreeDoc`).
///
/// # SAFETY
///
/// - `tree` must be a valid node pointer or NULL.
unsafe fn set_tree_doc(tree: *mut _xmlNode, doc: *mut _xmlDoc) {
    if tree.is_null() {
        return;
    }
    unsafe {
        let t = (*tree).type_;
        if t == XML_NAMESPACE_DECL as c_int {
            return;
        }
        if (*tree).doc != doc {
            if t == XML_ELEMENT_NODE as c_int {
                let mut prop = (*tree).properties;
                while !prop.is_null() {
                    if (*prop).type_ == XML_ATTRIBUTE_NODE as c_int {
                        set_tree_doc(prop as *mut _xmlNode, doc);
                    }
                    prop = (*prop).next;
                }
            }
            if t == XML_ENTITY_REF_NODE as c_int {
                /* The entity declaration of the document it came from. */
                (*tree).children = ptr::null_mut();
            } else {
                let mut child = (*tree).children;
                while !child.is_null() {
                    set_tree_doc(child, doc);
                    child = (*child).next;
                }
            }
            (*tree).doc = doc;
        }
    }
}

/// Copy a node/attribute name for a node being placed into `doc`.
///
/// # UPSTREAM-PARITY (tree.c xmlStaticCopyNode / xmlNewPropInternal)
///
/// When the target document owns a name dictionary, the copied name is
/// interned in that dictionary (`xmlDictLookup(doc->dict, name, -1)`) rather
/// than heap-duplicated. This is load-bearing: lxml's tag matching
/// (`_MultiTagMatcher`, `iterchildren(tag)`, ElementPath predicates) compares
/// name pointers against `xmlDictLookup`/`xmlDictExists` results, so a node
/// copied into a dict-owning document with a heap name becomes invisible to
/// address-based iteration (`test_elementpath.test_find` after
/// `elem[1] = deepcopy(elem[2])`). Without a dictionary the name is
/// heap-copied, matching upstream's non-dict branch.
///
/// # SAFETY
///
/// - `name` must be NULL or a valid NUL-terminated `xmlChar` string.
/// - `doc` must be NULL or a valid `_xmlDoc` whose dictionary outlives the copy.
/// - `node_type` must be the `_xmlNode.type` of the node whose name is copied.
unsafe fn copy_name_into_doc(
    name: *const xmlChar,
    doc: *mut _xmlDoc,
    node_type: c_int,
) -> *const xmlChar {
    if name.is_null() {
        return ptr::null();
    }
    // UPSTREAM-PARITY (tree.c xmlStaticCopyNode): the shared static name
    // markers `xmlStringText` / `xmlStringTextNoenc` / `xmlStringComment` are
    // kept by POINTER, never copied or interned. Text/comment/PI nodes are
    // identified across the tree code (and by consumers) by `node->name`
    // pointing at one of these globals; replacing it with a dictionary copy
    // breaks that identity.
    if crate::libxml2::xml::tree::is_static_node_name(name) {
        return name;
    }
    // Text and comment nodes have the "text"/"comment" marker as their name.
    // The candidate represents that marker as a heap string (upstream uses the
    // shared statics and, in xmlStaticCopyNode, only interns "real" names).
    // Interning it would make the marker dict-owned while `xmlNodeSetDoc`
    // deliberately does not migrate text/comment names across documents, so a
    // clone moved into another doc would keep a pointer into the source
    // document's dictionary and double-free at teardown (PHP modern-DOM
    // clone/adopt). Keep the marker a plain heap copy instead, matching the
    // non-dict upstream branch.
    if node_type == XML_TEXT_NODE as c_int || node_type == XML_COMMENT_NODE as c_int {
        return xml_strdup(name);
    }
    // UPSTREAM-PARITY (tree.c xmlStaticCopyNode): when the target document
    // owns a name dictionary the copied name is interned in it
    // (`xmlDictLookup(doc->dict, name, -1)`), else heap-duplicated. This is
    // load-bearing for lxml's address-based tag matching (`_MultiTagMatcher`,
    // `iterchildren(tag)`, ElementPath predicates).
    if !doc.is_null() {
        let dict = unsafe { (*doc).dict };
        if !dict.is_null() {
            let interned = unsafe {
                crate::libxml2::xml::dictionary::dict_lookup(
                    dict as *mut crate::libxml2::xml::dictionary::Dict,
                    name,
                    -1,
                )
            };
            if !interned.is_null() {
                return interned;
            }
        }
    }
    xml_strdup(name)
}

/// Port of upstream tree.c `xmlCopyDoc`: the document alone, or with its
/// internal subset and tree when `recursive`. Returns the copy or NULL on
/// allocation failure.
///
/// # SAFETY
///
/// - `doc` must be a valid document pointer or NULL.
pub(crate) unsafe fn copy_doc(doc: *const _xmlDoc, recursive: c_int) -> *mut _xmlDoc {
    if doc.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let d = &*doc;
        let ret = crate::libxml2::xml::tree::new_doc(d.version);
        if ret.is_null() {
            return ptr::null_mut();
        }
        (*ret).type_ = d.type_;
        (*ret).encoding = xml_strdup(d.encoding);
        (*ret).URL = xml_strdup(d.URL);
        (*ret).charset = d.charset;
        (*ret).compression = d.compression;
        (*ret).standalone = d.standalone;
        let mut failed = ((*ret).encoding.is_null() && !d.encoding.is_null())
            || ((*ret).URL.is_null() && !d.URL.is_null());
        if recursive != 0 && !failed {
            if !d.intSubset.is_null() {
                (*ret).intSubset = copy_dtd_internal(d.intSubset);
                failed = (*ret).intSubset.is_null();
                set_tree_doc((*ret).intSubset.cast(), ret);
            }
            if !failed && !d.oldNs.is_null() {
                (*ret).oldNs = copy_namespace_list(d.oldNs);
                failed = (*ret).oldNs.is_null();
            }
            if !failed && !d.children.is_null() {
                (*ret).children = static_copy_node_list(d.children, ret, ret.cast());
                failed = (*ret).children.is_null();
                let mut node = (*ret).children;
                while !node.is_null() {
                    (*ret).last = node;
                    node = (*node).next;
                }
            }
        }
        if failed {
            crate::libxml2::xml::tree::free_doc(ret);
            return ptr::null_mut();
        }
        ret
    }
}

/// Port of upstream tree.c `xmlStaticCopyNode`: copy `node` into document
/// `doc` with parent `parent`; `extended` is 0 (shallow), 1 (deep) or 2
/// (shallow plus properties/namespaces). Returns the copy or NULL on
/// allocation failure.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
/// - `doc` / `parent` may be NULL.
unsafe fn static_copy_node(
    node: *const _xmlNode,
    doc: *mut _xmlDoc,
    parent: *mut _xmlNode,
    extended: c_int,
) -> *mut _xmlNode {
    if node.is_null() {
        return ptr::null_mut();
    }
    let n = unsafe { &*node };
    match n.type_ {
        t if t == XML_TEXT_NODE as c_int
            || t == XML_CDATA_SECTION_NODE as c_int
            || t == XML_ELEMENT_NODE as c_int
            || t == XML_DOCUMENT_FRAG_NODE as c_int
            || t == XML_ENTITY_REF_NODE as c_int
            || t == XML_PI_NODE as c_int
            || t == XML_COMMENT_NODE as c_int
            || t == XML_XINCLUDE_START as c_int
            || t == XML_XINCLUDE_END as c_int => {}
        t if t == XML_ATTRIBUTE_NODE as c_int => {
            return copy_prop_internal(doc, parent, node as *mut _xmlAttr) as *mut _xmlNode;
        }
        t if t == XML_NAMESPACE_DECL as c_int => {
            return copy_namespace_list(node as *mut _xmlNs) as *mut _xmlNode;
        }
        t if t == XML_DOCUMENT_NODE as c_int || t == XML_HTML_DOCUMENT_NODE as c_int => {
            return copy_doc(node as *const _xmlDoc, extended) as *mut _xmlNode;
        }
        // A document type (xmlCopyDtd copies one) or a declaration.
        _ => {
            return ptr::null_mut();
        }
    }

    let ret = xmlMallocZero(size_of::<_xmlNode>()) as *mut _xmlNode;
    if ret.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        (*ret).type_ = n.type_;
        (*ret).doc = doc;
        (*ret).parent = parent;
        if !n.name.is_null() {
            (*ret).name = copy_name_into_doc(n.name, doc, n.type_);
            if (*ret).name.is_null() {
                free_node(ret);
                return ptr::null_mut();
            }
        }
        if n.type_ != XML_ELEMENT_NODE as c_int
            && !n.content.is_null()
            && n.type_ != XML_ENTITY_REF_NODE as c_int
            && n.type_ != XML_XINCLUDE_END as c_int
            && n.type_ != XML_XINCLUDE_START as c_int
        {
            (*ret).content = xml_strdup(n.content);
            if (*ret).content.is_null() {
                free_node(ret);
                return ptr::null_mut();
            }
        } else if n.type_ == XML_ELEMENT_NODE as c_int {
            (*ret).line = n.line;
        }
    }

    if extended == 0 {
        return ret;
    }

    // Namespace declarations, namespace reconciliation and properties.
    if (n.type_ == XML_ELEMENT_NODE as c_int || n.type_ == XML_XINCLUDE_START as c_int)
        && !n.nsDef.is_null()
    {
        let nsdef = copy_namespace_list(n.nsDef);
        if nsdef.is_null() {
            free_node(ret);
            return ptr::null_mut();
        }
        unsafe { (*ret).nsDef = nsdef };
    }

    if n.type_ == XML_ELEMENT_NODE as c_int && !n.ns.is_null() {
        let mut ns = search_ns(doc, ret, unsafe { (*n.ns).prefix });
        if ns.is_null() {
            /* Search it in the original tree and add it at the top. */
            ns = search_ns(unsafe { (*n.ns).context }, node as *mut _xmlNode, unsafe {
                (*n.ns).prefix
            });
            if !ns.is_null() {
                let mut root = ret;
                while unsafe { !(*root).parent.is_null() } {
                    root = unsafe { (*root).parent };
                }
                let newns = new_ns(root, unsafe { (*ns).href }, unsafe { (*ns).prefix });
                if newns.is_null() {
                    free_node(ret);
                    return ptr::null_mut();
                }
                unsafe { (*ret).ns = newns };
            } else {
                let newns = new_reconciled_ns(ret, n.ns);
                if newns.is_null() {
                    free_node(ret);
                    return ptr::null_mut();
                }
                unsafe { (*ret).ns = newns };
            }
        } else {
            /* reference the existing namespace definition in our own tree */
            unsafe { (*ret).ns = ns };
        }
    }

    if n.type_ == XML_ELEMENT_NODE as c_int && !n.properties.is_null() {
        let props = copy_prop_list(ret, n.properties);
        if props.is_null() {
            free_node(ret);
            return ptr::null_mut();
        }
        unsafe { (*ret).properties = props };
    }

    if n.type_ == XML_ENTITY_REF_NODE as c_int {
        unsafe {
            let children = if doc.is_null() || (*node).doc != doc {
                get_doc_entity(doc, (*ret).name) as *mut _xmlNode
            } else {
                (*node).children
            };
            (*ret).children = children;
            (*ret).last = children;
        }
    } else if !n.children.is_null() && extended != 2 {
        let mut cur = n.children;
        let mut insert = ret;
        while !cur.is_null() {
            let copy = static_copy_node(cur, doc, insert, 2);
            if copy.is_null() {
                free_node(ret);
                return ptr::null_mut();
            }
            unsafe {
                /* Check for coalesced text nodes */
                if (*insert).last != copy {
                    if (*insert).last.is_null() {
                        (*insert).children = copy;
                    } else {
                        (*copy).prev = (*insert).last;
                        (*(*insert).last).next = copy;
                    }
                    (*insert).last = copy;
                }

                if (*cur).type_ != XML_ENTITY_REF_NODE as c_int && !(*cur).children.is_null() {
                    cur = (*cur).children;
                    insert = copy;
                    continue;
                }
            }
            loop {
                unsafe {
                    if !(*cur).next.is_null() {
                        cur = (*cur).next;
                        break;
                    }
                    cur = (*cur).parent;
                    insert = (*insert).parent;
                    if std::ptr::eq(cur, node) {
                        cur = ptr::null_mut();
                        break;
                    }
                }
            }
        }
    }

    ret
}

/// Port of upstream tree.c `xmlStaticCopyNodeList`.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
/// - `doc` / `parent` may be NULL.
unsafe fn static_copy_node_list(
    node: *const _xmlNode,
    doc: *mut _xmlDoc,
    parent: *mut _xmlNode,
) -> *mut _xmlNode {
    let mut ret: *mut _xmlNode = ptr::null_mut();
    let mut p: *mut _xmlNode = ptr::null_mut();
    let mut new_subset: *mut _xmlDtd = ptr::null_mut();
    let mut linked_subset: c_int = 0;

    let mut cur = node;
    while !cur.is_null() {
        unsafe {
            let next = (*cur).next;
            let mut q: *mut _xmlNode = ptr::null_mut();
            if (*cur).type_ == XML_DTD_NODE as c_int {
                if doc.is_null() {
                    cur = next;
                    continue;
                }
                if (*doc).intSubset.is_null() && new_subset.is_null() {
                    q = copy_dtd_internal(cur as *mut _xmlDtd) as *mut _xmlNode;
                    if q.is_null() {
                        free_node_list(ret);
                        if !new_subset.is_null() {
                            free_dtd_internal(new_subset);
                        }
                        return ptr::null_mut();
                    }
                    set_tree_doc(q, doc);
                    (*q).parent = parent;
                    new_subset = q as *mut _xmlDtd;
                } else {
                    linked_subset = 1;
                    q = (*doc).intSubset as *mut _xmlNode;
                    /* Unlink */
                    if (*q).prev.is_null() {
                        if !(*q).parent.is_null() {
                            (*(*q).parent).children = (*q).next;
                        }
                    } else {
                        (*(*q).prev).next = (*q).next;
                    }
                    if (*q).next.is_null() {
                        if !(*q).parent.is_null() {
                            (*(*q).parent).last = (*q).prev;
                        }
                    } else {
                        (*(*q).next).prev = (*q).prev;
                    }
                    (*q).parent = parent;
                    (*q).next = ptr::null_mut();
                    (*q).prev = ptr::null_mut();
                }
            } else {
                q = static_copy_node(cur, doc, parent, 1);
            }
            if q.is_null() {
                free_node_list(ret);
                if !new_subset.is_null() {
                    free_dtd_internal(new_subset);
                }
                if linked_subset != 0 && !doc.is_null() {
                    (*(*doc).intSubset).next = ptr::null_mut();
                    (*(*doc).intSubset).prev = ptr::null_mut();
                }
                return ptr::null_mut();
            }
            if ret.is_null() {
                (*q).prev = ptr::null_mut();
                ret = q;
                p = q;
            } else if p != q {
                (*p).next = q;
                (*q).prev = p;
                p = q;
            }
            cur = next;
        }
    }
    if !doc.is_null() && !new_subset.is_null() {
        unsafe { (*doc).intSubset = new_subset };
    }
    ret
}

/// Port of upstream tree.c `xmlCopyPropInternal`.
///
/// # SAFETY
///
/// - `doc` / `target` / `cur` must be valid pointers or NULL.
unsafe fn copy_prop_internal(
    doc: *mut _xmlDoc,
    target: *mut _xmlNode,
    cur: *mut _xmlAttr,
) -> *mut _xmlAttr {
    if cur.is_null() {
        return ptr::null_mut();
    }
    if !target.is_null() && unsafe { (*target).type_ } != XML_ELEMENT_NODE as c_int {
        return ptr::null_mut();
    }

    // Choose the owning document exactly like upstream xmlNewDocProp.
    let ret_doc: *mut _xmlDoc = if !target.is_null() {
        unsafe { (*target).doc }
    } else if !doc.is_null() {
        doc
    } else if !unsafe { (*cur).parent }.is_null() {
        unsafe { (*(*cur).parent).doc }
    } else if !unsafe { (*cur).children }.is_null() {
        unsafe { (*(*cur).children).doc }
    } else {
        ptr::null_mut()
    };

    let ret = xmlMallocZero(size_of::<_xmlAttr>()) as *mut _xmlAttr;
    if ret.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        (*ret).type_ = XML_ATTRIBUTE_NODE as c_int;
        (*ret).name = copy_name_into_doc((*cur).name, ret_doc, XML_ATTRIBUTE_NODE as c_int);

        if !(*cur).name.is_null() && (*ret).name.is_null() {
            xmlFreeImpl(ret as *mut c_void);
            return ptr::null_mut();
        }
        (*ret).doc = ret_doc;
        (*ret).parent = target;

        if !(*cur).ns.is_null() && !target.is_null() {
            let mut ns = search_ns((*target).doc, target, (*(*cur).ns).prefix);
            if ns.is_null() {
                /* not in the new tree scope: search the original tree */
                let orig_parent = (*cur).parent;
                if !orig_parent.is_null() {
                    ns = search_ns((*orig_parent).doc, orig_parent, (*(*cur).ns).prefix);
                }
                if !ns.is_null() {
                    let mut root = target;
                    let mut pred: *mut _xmlNode = ptr::null_mut();
                    while !(*root).parent.is_null() {
                        pred = root;
                        root = (*root).parent;
                    }
                    if root == (*target).doc as *mut _xmlNode {
                        root = pred;
                    }
                    (*ret).ns = new_ns(root, (*ns).href, (*ns).prefix);
                    if (*ret).ns.is_null() {
                        free_prop_internal(ret);
                        return ptr::null_mut();
                    }
                }
            } else if !(*ns).href.is_null()
                && !(*(*cur).ns).href.is_null()
                && crate::libxml2::abi::exports_xml2::xmlStrEqual((*ns).href, (*(*cur).ns).href)
                    != 0
            {
                /* the nice case */
                (*ret).ns = ns;
            } else {
                /* we need a new reconciled namespace */
                let newns = new_reconciled_ns(target, (*cur).ns);
                if newns.is_null() {
                    free_prop_internal(ret);
                    return ptr::null_mut();
                }
                (*ret).ns = newns;
            }
        }

        if !(*cur).children.is_null() {
            let children = static_copy_node_list((*cur).children, ret_doc, ret as *mut _xmlNode);
            if children.is_null() {
                free_prop_internal(ret);
                return ptr::null_mut();
            }
            (*ret).children = children;
            let mut tmp = children;
            while !tmp.is_null() {
                if (*tmp).next.is_null() {
                    (*ret).last = tmp;
                }
                tmp = (*tmp).next;
            }
        }
        /* NOTE: upstream registers ID attributes (xmlAddIDSafe) here; this
         * crate keeps no ID table, so the copy is not ID-registered. */
    }

    ret
}

/// Free a property (upstream xmlFreeProp, tree.c).
///
/// # SAFETY
///
/// - `prop` must be a valid attribute pointer or NULL.
unsafe fn free_prop_internal(prop: *mut _xmlAttr) {
    if prop.is_null() {
        return;
    }
    unsafe {
        if !(*prop).name.is_null() {
            xmlFreeImpl((*prop).name as *mut c_void);
        }
        if !(*prop).children.is_null() {
            free_node_list((*prop).children);
        }
        xmlFreeImpl(prop as *mut c_void);
    }
}

/// Free a node (upstream xmlFreeNode, tree.c). DTD nodes route to the DTD
/// deallocator.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
unsafe fn free_node(node: *mut _xmlNode) {
    if node.is_null() {
        return;
    }
    unsafe {
        let t = (*node).type_;
        if t == XML_DTD_NODE as c_int {
            free_dtd_internal(node as *mut _xmlDtd);
            return;
        }
        if !(*node).name.is_null() {
            xmlFreeImpl((*node).name as *mut c_void);
        }
        if !(*node).content.is_null()
            && t != XML_ATTRIBUTE_NODE as c_int
            && t != XML_ENTITY_REF_NODE as c_int
        {
            xmlFreeImpl((*node).content as *mut c_void);
        }
        if !(*node).properties.is_null() {
            let mut cur = (*node).properties;
            while !cur.is_null() {
                let next = (*cur).next;
                free_prop_internal(cur);
                cur = next;
            }
        }
        if !(*node).children.is_null() {
            free_node_list((*node).children);
        }
        xmlFreeImpl(node as *mut c_void);
    }
}

/// Copy a namespace (upstream tree.c `xmlCopyNamespace`).
///
/// # SAFETY
///
/// - `cur` must be a valid namespace pointer or NULL.
pub unsafe fn xmlCopyNamespace(cur: *mut _xmlNs) -> *mut _xmlNs {
    crate::libxml2::c_heap(|| {
        if cur.is_null() {
            return ptr::null_mut();
        }
        if unsafe { (*cur).type_ } != XML_NAMESPACE_DECL as c_int {
            return ptr::null_mut();
        }
        unsafe { new_ns(ptr::null_mut(), (*cur).href, (*cur).prefix) }
    })
}


/// Internal copy of a namespace list; on allocation failure the partial
/// list is freed and NULL returned (upstream xmlCopyNamespaceList).
unsafe fn copy_namespace_list(cur: *mut _xmlNs) -> *mut _xmlNs {
    let mut ret: *mut _xmlNs = ptr::null_mut();
    let mut p: *mut _xmlNs = ptr::null_mut();
    let mut c = cur;
    while !c.is_null() {
        let q = xmlCopyNamespace(c);
        if q.is_null() {
            free_ns_list(ret);
            return ptr::null_mut();
        }
        if p.is_null() {
            ret = q;
            p = q;
        } else {
            unsafe { (*p).next = q };
            p = q;
        }
        c = unsafe { (*c).next };
    }
    ret
}

/// Free a namespace list (upstream xmlFreeNsList).
///
/// # SAFETY
///
/// - `ns` must be a valid namespace pointer or NULL.
unsafe fn free_ns_list(ns: *mut _xmlNs) {
    let mut cur = ns;
    while !cur.is_null() {
        let next = unsafe { (*cur).next };
        unsafe {
            if !(*cur).href.is_null() {
                xmlFreeImpl((*cur).href as *mut c_void);
            }
            if !(*cur).prefix.is_null() {
                xmlFreeImpl((*cur).prefix as *mut c_void);
            }
            xmlFreeImpl(cur as *mut c_void);
        }
        cur = next;
    }
}

/// Create a copy of the attribute `cur`; the copy's parent pointer is set
/// to `target` but the attribute is not linked on the target element
/// (upstream tree.c `xmlCopyProp`).
///
/// # SAFETY
///
/// - `target` / `cur` must be valid pointers or NULL.
pub unsafe fn xmlCopyProp(target: *mut _xmlNode, cur: *mut _xmlAttr) -> *mut _xmlAttr {
    crate::libxml2::c_heap(|| copy_prop_internal(ptr::null_mut(), target, cur))
}


/// Internal copy of an attribute list (upstream xmlCopyPropList).
unsafe fn copy_prop_list(target: *mut _xmlNode, cur: *mut _xmlAttr) -> *mut _xmlAttr {
    if !target.is_null() && unsafe { (*target).type_ } != XML_ELEMENT_NODE as c_int {
        return ptr::null_mut();
    }
    let mut ret: *mut _xmlAttr = ptr::null_mut();
    let mut p: *mut _xmlAttr = ptr::null_mut();
    let mut c = cur;
    while !c.is_null() {
        let q = xmlCopyProp(target, c);
        if q.is_null() {
            free_prop_list(ret);
            return ptr::null_mut();
        }
        if p.is_null() {
            ret = q;
            p = q;
        } else {
            unsafe {
                (*p).next = q;
                (*q).prev = p;
            }
            p = q;
        }
        c = unsafe { (*c).next };
    }
    ret
}

/// Free a property list (upstream xmlFreePropList).
///
/// # SAFETY
///
/// - `prop` must be a valid attribute pointer or NULL.
unsafe fn free_prop_list(prop: *mut _xmlAttr) {
    let mut cur = prop;
    while !cur.is_null() {
        let next = unsafe { (*cur).next };
        free_prop_internal(cur);
        cur = next;
    }
}


/// Copy a node into another document (upstream tree.c `xmlDocCopyNode`).
/// `recursive` 0 = shallow, 1 = deep, 2 = shallow with properties and
/// namespaces.
///
/// # SAFETY
///
/// - `node` / `doc` must be valid pointers or NULL.
pub unsafe fn xmlDocCopyNode(
    node: *mut _xmlNode,
    doc: *mut _xmlDoc,
    recursive: c_int,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| static_copy_node(node, doc, ptr::null_mut(), recursive))
}

/// Copy a node list and all children into a new document (upstream tree.c
/// `xmlDocCopyNodeList`).
///
/// # SAFETY
///
/// - `doc` / `node` must be valid pointers or NULL.
pub unsafe fn xmlDocCopyNodeList(
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
) -> *mut _xmlNode {
    crate::libxml2::c_heap(|| static_copy_node_list(node, doc, ptr::null_mut()))
}





/// Copy a DTD (upstream tree.c `xmlCopyDtd`): fresh DTD node plus copies of
/// all declaration tables.
///
/// # SAFETY
///
/// - `dtd` must be a valid DTD pointer or NULL.
pub unsafe fn xmlCopyDtd(dtd: *mut _xmlDtd) -> *mut _xmlDtd {
    crate::libxml2::c_heap(|| copy_dtd_internal(dtd))
}

/// Internal `xmlCopyDtd` implementation.
unsafe fn copy_dtd_internal(dtd: *mut _xmlDtd) -> *mut _xmlDtd {
    if dtd.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let d = &*dtd;
        let ret =
            crate::libxml2::xml::tree::new_dtd(ptr::null_mut(), d.name, d.ExternalID, d.SystemID);
        if ret.is_null() {
            return ptr::null_mut();
        }
        if !d.entities.is_null() {
            let t = xmlCopyEntitiesTable(d.entities);
            if t.is_null() {
                free_dtd_internal(ret);
                return ptr::null_mut();
            }
            (*ret).entities = t;
        }
        if !d.notations.is_null() {
            let t = xmlCopyNotationTable(d.notations);
            if t.is_null() {
                free_dtd_internal(ret);
                return ptr::null_mut();
            }
            (*ret).notations = t;
        }
        if !d.elements.is_null() {
            let t = xmlCopyElementTable(d.elements);
            if t.is_null() {
                free_dtd_internal(ret);
                return ptr::null_mut();
            }
            (*ret).elements = t;
        }
        if !d.attributes.is_null() {
            let t = xmlCopyAttributeTable(d.attributes);
            if t.is_null() {
                free_dtd_internal(ret);
                return ptr::null_mut();
            }
            (*ret).attributes = t;
        }
        if !d.pentities.is_null() {
            let t = xmlCopyEntitiesTable(d.pentities);
            if t.is_null() {
                free_dtd_internal(ret);
                return ptr::null_mut();
            }
            (*ret).pentities = t;
        }

        /* Link the copy's children to the declarations in the copied
         * tables (upstream xmlCopyDtd). */
        let mut cur = d.children;
        let mut p: *mut _xmlNode = ptr::null_mut();
        while !cur.is_null() {
            let mut q: *mut _xmlNode = ptr::null_mut();
            let ct = (*cur).type_;
            if ct == XML_ENTITY_DECL as c_int {
                let tmp = cur as *mut _xmlEntity;
                match (*tmp).etype {
                    t if t == XML_INTERNAL_GENERAL_ENTITY as c_int
                        || t == XML_EXTERNAL_GENERAL_PARSED_ENTITY as c_int
                        || t == XML_EXTERNAL_GENERAL_UNPARSED_ENTITY as c_int =>
                    {
                        q = crate::libxml2::xml::entities::get_entity_from_dtd(ret, (*tmp).name)
                            as *mut _xmlNode;
                    }
                    t if t == XML_INTERNAL_PARAMETER_ENTITY as c_int
                        || t == XML_EXTERNAL_PARAMETER_ENTITY as c_int =>
                    {
                        q = crate::libxml2::xml::hash::hash_lookup(
                            (*ret).pentities as *mut crate::libxml2::xml::hash::HashTable,
                            (*tmp).name,
                        ) as *mut _xmlNode;
                    }
                    _ => {}
                }
            } else if ct == XML_ELEMENT_DECL as c_int {
                let tmp = cur as *mut _xmlElement;
                q = crate::libxml2::xml::dtd::get_element_decl(ret, (*tmp).name) as *mut _xmlNode;
            } else if ct == XML_ATTRIBUTE_DECL as c_int {
                let tmp = cur as *mut _xmlAttribute;
                q = crate::libxml2::xml::hash::hash_lookup3(
                    (*ret).attributes as *mut crate::libxml2::xml::hash::HashTable,
                    (*tmp).name,
                    (*tmp).prefix,
                    (*tmp).elem,
                ) as *mut _xmlNode;
            } else if ct == XML_COMMENT_NODE as c_int {
                q = copy_node(cur, 0);
                if q.is_null() {
                    free_dtd_internal(ret);
                    return ptr::null_mut();
                }
            }

            if !q.is_null() {
                if p.is_null() {
                    (*ret).children = q;
                } else {
                    (*p).next = q;
                }
                (*q).prev = p;
                (*q).parent = ret.cast();
                (*q).next = ptr::null_mut();
                (*ret).last = q;
                p = q;
            }
            cur = (*cur).next;
        }
        ret
    }
}

/// Free a DTD (upstream xmlFreeDtd, tree.c).
///
/// # SAFETY
///
/// - `dtd` must be a valid DTD pointer or NULL.
unsafe fn free_dtd_internal(dtd: *mut _xmlDtd) {
    if dtd.is_null() {
        return;
    }
    unsafe {
        // UPSTREAM-PARITY (tree.c xmlFreeDtd): declaration nodes in the child
        // list are owned by the hash tables and freed by the deallocators
        // below; only non-declaration children (comments, PIs) are freed here.
        // This must run BEFORE the hash tables are freed so the decl nodes are
        // still alive when their type is inspected.
        if !(*dtd).children.is_null() {
            let mut c = (*dtd).children;
            while !c.is_null() {
                let next = (*c).next;
                let t = (*c).type_;
                if t != crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_DECL as c_int
                    && t != crate::libxml2::abi::types::xmlElementType::XML_ATTRIBUTE_DECL as c_int
                    && t != crate::libxml2::abi::types::xmlElementType::XML_ENTITY_DECL as c_int
                {
                    free_node(c);
                }
                c = next;
            }
        }
        if !(*dtd).name.is_null() {
            xmlFreeImpl((*dtd).name as *mut c_void);
        }
        if !(*dtd).ExternalID.is_null() {
            xmlFreeImpl((*dtd).ExternalID as *mut c_void);
        }
        if !(*dtd).SystemID.is_null() {
            xmlFreeImpl((*dtd).SystemID as *mut c_void);
        }

        unsafe fn free_notation_wrapper(payload: *mut c_void, _name: *mut u8) {
            crate::libxml2::xml::dtd::free_notation(payload as *mut _xmlNotation);
        }
        unsafe fn free_element_wrapper(payload: *mut c_void, _name: *mut u8) {
            crate::libxml2::xml::dtd::free_element(payload as *mut _xmlElement);
        }
        unsafe fn free_attribute_wrapper(payload: *mut c_void, _name: *mut u8) {
            crate::libxml2::xml::dtd::free_attribute(payload as *mut _xmlAttribute);
        }
        unsafe fn free_entity_wrapper(payload: *mut c_void, _name: *mut u8) {
            crate::libxml2::xml::entities::free_entity(payload as *mut _xmlEntity);
        }

        if !(*dtd).notations.is_null() {
            crate::libxml2::xml::hash::hash_free(
                (*dtd).notations as *mut crate::libxml2::xml::hash::HashTable,
                Some(free_notation_wrapper),
            );
        }
        if !(*dtd).elements.is_null() {
            crate::libxml2::xml::hash::hash_free(
                (*dtd).elements as *mut crate::libxml2::xml::hash::HashTable,
                Some(free_element_wrapper),
            );
        }
        if !(*dtd).attributes.is_null() {
            crate::libxml2::xml::hash::hash_free(
                (*dtd).attributes as *mut crate::libxml2::xml::hash::HashTable,
                Some(free_attribute_wrapper),
            );
        }
        if !(*dtd).entities.is_null() {
            crate::libxml2::xml::hash::hash_free(
                (*dtd).entities as *mut crate::libxml2::xml::hash::HashTable,
                Some(free_entity_wrapper),
            );
        }
        if !(*dtd).pentities.is_null() {
            crate::libxml2::xml::hash::hash_free(
                (*dtd).pentities as *mut crate::libxml2::xml::hash::HashTable,
                Some(free_entity_wrapper),
            );
        }
        xmlFreeImpl(dtd as *mut c_void);
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Table copies (valid.h / entities.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Hash copier callbacks wrapping the crate's declaration copiers (upstream
/// valid.c `xmlCopyElement`/`xmlCopyAttribute`/`xmlCopyNotation`,
/// entities.c `xmlCopyEntity`).
unsafe fn copy_element_cb(payload: *mut c_void, _name: *const xmlChar) -> *mut c_void {
    crate::libxml2::xml::dtd::copy_element(payload as *mut _xmlElement) as *mut c_void
}

unsafe fn copy_attribute_cb(payload: *mut c_void, _name: *const xmlChar) -> *mut c_void {
    crate::libxml2::xml::dtd::copy_attribute_decl(payload as *mut _xmlAttribute) as *mut c_void
}

unsafe fn copy_notation_cb(payload: *mut c_void, _name: *const xmlChar) -> *mut c_void {
    crate::libxml2::xml::dtd::copy_notation(payload as *mut _xmlNotation) as *mut c_void
}

unsafe fn copy_entity_cb(payload: *mut c_void, _name: *const xmlChar) -> *mut c_void {
    crate::libxml2::xml::entities::copy_entity(payload as *mut _xmlEntity) as *mut c_void
}

/// Build a copy of an element table (upstream valid.c
/// `xmlCopyElementTable`).
///
/// # SAFETY
///
/// - `table` must be a valid hash-table pointer or NULL.
pub unsafe fn xmlCopyElementTable(table: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_copy(
            table as *mut crate::libxml2::xml::hash::HashTable,
            Some(copy_element_cb),
        ) as *mut c_void
    })
}

/// Build a copy of an attribute table (upstream valid.c
/// `xmlCopyAttributeTable`).
///
/// # SAFETY
///
/// - `table` must be a valid hash-table pointer or NULL.
pub unsafe fn xmlCopyAttributeTable(table: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_copy(
            table as *mut crate::libxml2::xml::hash::HashTable,
            Some(copy_attribute_cb),
        ) as *mut c_void
    })
}

/// Build a copy of a notation table (upstream valid.c
/// `xmlCopyNotationTable`).
///
/// # SAFETY
///
/// - `table` must be a valid hash-table pointer or NULL.
pub unsafe fn xmlCopyNotationTable(table: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_copy(
            table as *mut crate::libxml2::xml::hash::HashTable,
            Some(copy_notation_cb),
        ) as *mut c_void
    })
}

/// Build a copy of an entities table (upstream entities.c
/// `xmlCopyEntitiesTable`).
///
/// # SAFETY
///
/// - `table` must be a valid hash-table pointer or NULL.
pub unsafe fn xmlCopyEntitiesTable(table: *mut c_void) -> *mut c_void {
    crate::libxml2::c_heap(|| {
        crate::libxml2::xml::hash::hash_copy(
            table as *mut crate::libxml2::xml::hash::HashTable,
            Some(copy_entity_cb),
        ) as *mut c_void
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// DTD declaration dumps (valid.h / entities.h)
// ═══════════════════════════════════════════════════════════════════════════════















// ═══════════════════════════════════════════════════════════════════════════════
// xmlAttrSerializeTxtContent (tree.h / xmlsave.c)
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// Serialization front-ends (xmlsave.c / tree.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Serialize an XML node to an output buffer (upstream xmlsave.c
/// `xmlNodeDumpOutput`). `level` is clamped to [0, 100]. The `encoding`
/// argument selects the output encoding upstream; this crate serializes
/// UTF-8 only, so it is accepted but has no effect.
///
/// # SAFETY
///
/// - `buf` must be a valid xmlOutputBuffer pointer.
/// - `doc` / `cur` must be valid pointers or NULL; `cur` must be non-NULL.
/// - `encoding` must be a valid C string or NULL.
pub unsafe fn xmlNodeDumpOutput(
    buf: *mut _xmlOutputBuffer,
    doc: *mut _xmlDoc,
    cur: *mut _xmlNode,
    level: c_int,
    format: c_int,
    _encoding: *const c_char,
) {
    crate::libxml2::c_heap(|| {
        if buf.is_null() || cur.is_null() {
            return;
        }
        let level = level.clamp(0, 100);
        let tmp = io::buf_create(-1);
        if tmp.is_null() {
            return;
        }
        // UPSTREAM-PARITY (xmlsave.c xmlNodeDumpOutput): when the document's
        // DTD is an XHTML DTD, serialize via xhtmlNodeDumpOutput — a bare
        // <html> element gets the XHTML namespace and non-empty elements are
        // open/close serialized.
        let xhtml = xml_is_xhtml(doc);
        unsafe {
            serialize_node_opts_xhtml(cur, tmp, format, level, ptr::null(), 0, ptr::null(), xhtml);
        }
        let content = io::buf_content(tmp);
        let len = io::buf_length(tmp);
        if !content.is_null() && len > 0 {
            io::output_buffer_write(buf, len, content as *const c_char);
        }
        io::buf_free(tmp);
    })
}


/// Serialize an XML document to a `FILE` (upstream xmlsave.c
/// `xmlDocFormatDump`). Returns the number of bytes written, or -1 on
/// failure.
/// Serialize a document for the `xmlDocDump*` / `xmlDocFormatDump` family and
/// return a buffer whose bytes are already in the effective output encoding.
///
/// Thin ABI-side wrapper over [`crate::libxml2::xml::tree::doc_dump_to_encoding`].
unsafe fn doc_dump_to_encoding(
    doc: *mut _xmlDoc,
    effective_encoding: *const xmlChar,
    format: c_int,
) -> *mut _xmlBuffer {
    unsafe { crate::libxml2::xml::tree::doc_dump_to_encoding(doc, effective_encoding, format) }
}


/// Serialize an XML document to memory with the given encoding and format
/// flag (upstream xmlsave.c `xmlDocDumpFormatMemoryEnc`). When
/// `txt_encoding` is non-NULL it is written into the XML declaration;
/// output bytes are UTF-8. The returned buffer must be freed with
/// `xmlFree`.
///
/// # SAFETY
///
/// - `out_doc` must be a valid `xmlDoc*` or NULL.
/// - `doc_txt_ptr` / `doc_txt_len` must be valid pointers.
/// - `txt_encoding` must be a valid C string or NULL.
pub unsafe fn xmlDocDumpFormatMemoryEnc(
    out_doc: *mut _xmlDoc,
    doc_txt_ptr: *mut *mut xmlChar,
    doc_txt_len: *mut c_int,
    txt_encoding: *const c_char,
    format: c_int,
) {
    crate::libxml2::c_heap(|| {
        if !doc_txt_len.is_null() {
            unsafe { *doc_txt_len = 0 };
        }
        if doc_txt_ptr.is_null() {
            return;
        }
        unsafe { *doc_txt_ptr = ptr::null_mut() };
        if out_doc.is_null() {
            return;
        }

        // UPSTREAM-PARITY (xmlDocDumpInternal -> xmlSaveDocInternal):
        //   if (encoding == NULL) encoding = cur->encoding;
        // and the save context then owns an encoder for it.
        let effective_encoding: *const xmlChar = if txt_encoding.is_null() {
            unsafe { (*out_doc).encoding }
        } else {
            txt_encoding as *const xmlChar
        };

        let buf = unsafe { doc_dump_to_encoding(out_doc, effective_encoding, format) };
        if buf.is_null() {
            return;
        }

        let content = io::buf_content(buf);
        let len = io::buf_length(buf);

        if !content.is_null() && len > 0 {
            let result = xmlMallocImpl((len + 1) as usize) as *mut xmlChar;
            if !result.is_null() {
                ptr::copy_nonoverlapping(content, result, len as usize);
                unsafe {
                    *result.add(len as usize) = 0;
                    *doc_txt_ptr = result;
                    if !doc_txt_len.is_null() {
                        *doc_txt_len = len;
                    }
                }
            }
        }

        io::buf_free(buf);
    })
}


// ═══════════════════════════════════════════════════════════════════════════════
// Debug dumps (debugXML.h)
// ═══════════════════════════════════════════════════════════════════════════════
















