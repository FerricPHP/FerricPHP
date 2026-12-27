// Derived from libxslt 1.1.45 preproc.c (xsltNumberComp) and transform.c (xsltNumber). Similarity metric to original: 21%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! `xsl:number`: its precomputed data (preproc.c xsltNumberComp), kept in
//! `inst->psvi` and on `style->preComps` as C keeps it, and the
//! instruction (transform.c xsltNumber), which hands that data to
//! numbers.c xsltNumberFormat.

use crate::libxml2::abi::exports_xslt_compile::_xsltElemPreComp;
use crate::libxml2::abi::exports_xslt_exec::{_xsltNumberData, xsltNumberFormat};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::tree::get_prop;
use crate::libxml2::xslt::errors::{generic_error_msg, transform_error_msg};
use crate::libxml2::xslt::patterns::{xsltCompilePattern, xsltFreeCompMatchList};
use std::os::raw::{c_int, c_void};
use std::ptr;

/// `XSLT_FUNC_NUMBER` of xsltStyleType (xsltInternals.h).
pub(crate) const XSLT_FUNC_NUMBER: c_int = 10;

/// The precomputed data of an `xsl:number`: the common part of every
/// precomp, then the numbers.c data, whose strings and patterns are its
/// own.
#[repr(C)]
pub(crate) struct XsltNumberComp {
    base: _xsltElemPreComp,
    numdata: _xsltNumberData,
}

/// The bytes of a NUL-terminated string (empty for NULL).
unsafe fn cbytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        return &[];
    }
    core::slice::from_raw_parts(s, libc::strlen(s.cast()))
}

/// `sscanf(s, "%d", &n)` as glibc reads it: blanks, a sign and digits,
/// through strtol (saturating at the bounds of a long) and then the
/// conversion to int; None when no digit comes first.
fn scan_int(s: &[u8]) -> Option<c_int> {
    let mut i = s
        .iter()
        .position(|&c| !matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
        .unwrap_or(s.len());
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = s[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    // Past 2^64 the value only matters for its sign: strtol saturates.
    let mut value: i128 = 0;
    for &c in &s[i..i + digits] {
        value = (value * 10 + i128::from(c - b'0')).min(1 << 64);
    }
    let value = if negative { -value } else { value };
    let long = i64::try_from(value).unwrap_or(if negative { i64::MIN } else { i64::MAX });
    // The conversion of the long to int keeps its low 32 bits.
    #[allow(clippy::cast_possible_truncation)]
    Some(long as c_int)
}

/// The data of `inst` if `inst->psvi` holds an `xsl:number`'s.
unsafe fn number_comp_of(inst: *mut _xmlNode) -> *mut XsltNumberComp {
    let comp = (*inst).psvi.cast::<XsltNumberComp>();
    if comp.is_null() || (*comp).base.type_ != XSLT_FUNC_NUMBER || (*comp).base.inst != inst {
        return ptr::null_mut();
    }
    comp
}

/// xsltStylePreCompute for an `xsl:number` (xsltNumberComp), unless
/// `inst->psvi` is set already: the attributes are read and checked, and
/// the `count` and `from` patterns compiled, with C's errors and warnings.
/// Returns whether it was computed now.
///
/// # Safety
///
/// `style` and `cur` are NULL or valid; `cur` belongs to the stylesheet
/// tree.
pub(crate) unsafe fn xslt_number_comp(style: *mut _xsltStylesheet, cur: *mut _xmlNode) -> bool {
    if style.is_null() || cur.is_null() || (*cur).type_ != XML_ELEMENT_NODE as c_int {
        return false;
    }
    if !(*cur).psvi.is_null() {
        return false;
    }
    let comp = libc::calloc(1, core::mem::size_of::<XsltNumberComp>()).cast::<XsltNumberComp>();
    if comp.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            style,
            ptr::null_mut(),
            b"xsltNewStylePreComp : malloc failed\n",
        );
        (*style).errors += 1;
        return false;
    }
    (*comp).base.type_ = XSLT_FUNC_NUMBER;
    (*comp).base.inst = cur;
    (*comp).base.free = Some(free_number_comp_entry);
    (*comp).base.next = (*style).preComps.cast();
    (*style).preComps = comp.cast();
    (*cur).psvi = comp.cast();

    let data = &mut (*comp).numdata;
    data.doc = (*cur).doc;
    data.node = cur;
    data.value = get_prop(cur, c"value".as_ptr().cast());

    // xsltEvalStaticAttrValueTemplate: a format holding a '{' is an
    // attribute value template, evaluated at each use.
    let format = get_prop(cur, c"format".as_ptr().cast());
    if format.is_null() {
        data.has_format = 0;
        data.format = crate::libxml2::xml::string::bytes_to_xmlstr(b"");
    } else {
        data.has_format = 1;
        if cbytes(format).contains(&b'{') {
            libc::free(format.cast());
        } else {
            data.format = format;
        }
    }

    data.count = get_prop(cur, c"count".as_ptr().cast());
    data.from = get_prop(cur, c"from".as_ptr().cast());
    if !data.count.is_null() {
        data.countPat = xsltCompilePattern(data.count, (*cur).doc, cur, style, ptr::null_mut());
    }
    if !data.from.is_null() {
        data.fromPat = xsltCompilePattern(data.from, (*cur).doc, cur, style, ptr::null_mut());
    }

    let level = get_prop(cur, c"level".as_ptr().cast());
    if !level.is_null() {
        if matches!(cbytes(level), b"single" | b"multiple" | b"any") {
            data.level = level;
        } else {
            let mut m = b"xsl:number : invalid value ".to_vec();
            m.extend_from_slice(cbytes(level));
            m.extend_from_slice(b" for level\n");
            transform_error_msg(ptr::null_mut(), style, cur, &m);
            (*style).warnings += 1;
            libc::free(level.cast());
        }
    }

    let lang = get_prop(cur, c"lang".as_ptr().cast());
    if !lang.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            style,
            cur,
            b"xsl:number : lang attribute not implemented\n",
        );
        // XSLT_TODO, at its line in preproc.c.
        generic_error_msg(b"Unimplemented block at preproc.c:1459\n");
        libc::free(lang.cast());
    }

    let letter_value = get_prop(cur, c"letter-value".as_ptr().cast());
    if !letter_value.is_null() {
        match cbytes(letter_value) {
            b"alphabetic" => {
                transform_error_msg(
                    ptr::null_mut(),
                    style,
                    cur,
                    b"xsl:number : letter-value 'alphabetic' not implemented\n",
                );
                (*style).warnings += 1;
                generic_error_msg(b"Unimplemented block at preproc.c:1468\n");
            }
            b"traditional" => {
                transform_error_msg(
                    ptr::null_mut(),
                    style,
                    cur,
                    b"xsl:number : letter-value 'traditional' not implemented\n",
                );
                (*style).warnings += 1;
                generic_error_msg(b"Unimplemented block at preproc.c:1473\n");
            }
            other => {
                let mut m = b"xsl:number : invalid value ".to_vec();
                m.extend_from_slice(other);
                m.extend_from_slice(b" for letter-value\n");
                transform_error_msg(ptr::null_mut(), style, cur, &m);
                (*style).warnings += 1;
            }
        }
        libc::free(letter_value.cast());
    }

    let separator = get_prop(cur, c"grouping-separator".as_ptr().cast());
    if !separator.is_null() {
        let mut len = c_int::try_from(cbytes(separator).len()).unwrap_or(c_int::MAX);
        let ch = crate::libxml2::abi::exports_xslt_avt::xsltGetUTF8Char(separator, &mut len);
        data.groupingCharacterLen = len;
        data.groupingCharacter = ch.max(0);
        libc::free(separator.cast());
    }

    let size = get_prop(cur, c"grouping-size".as_ptr().cast());
    if size.is_null() {
        data.groupingCharacter = 0;
    } else {
        if let Some(n) = scan_int(cbytes(size)) {
            data.digitsPerGroup = n;
        }
        libc::free(size.cast());
    }

    // The default level.
    if data.value.is_null() && data.level.is_null() {
        data.level = crate::libxml2::xml::string::bytes_to_xmlstr(b"single");
    }
    true
}

/// Free an `xsl:number`'s precomputed data (xsltFreeStylePreComp).
///
/// # Safety
///
/// `comp` is NULL or was made by [`xslt_number_comp`] and is no longer
/// in any list.
pub(crate) unsafe fn free_number_comp(comp: *mut XsltNumberComp) {
    if comp.is_null() {
        return;
    }
    let data = &mut (*comp).numdata;
    for s in [data.value, data.format, data.count, data.from, data.level] {
        if !s.is_null() {
            libc::free(s.cast_mut().cast::<c_void>());
        }
    }
    xsltFreeCompMatchList(data.countPat);
    xsltFreeCompMatchList(data.fromPat);
    libc::free(comp.cast());
}

unsafe extern "C" fn free_number_comp_entry(comp: *mut c_void) {
    free_number_comp(comp.cast());
}

/// transform.c xsltNumber: `node` numbered as `inst` says, its text
/// appended at the insertion point.
///
/// # Safety
///
/// `ctxt` and `inst` are valid; `node` is NULL or valid.
pub(crate) unsafe fn xslt_number(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
) {
    let comp = number_comp_of(inst);
    if comp.is_null() {
        transform_error_msg(
            ctxt,
            ptr::null_mut(),
            inst,
            b"xsl:number : compilation failed\n",
        );
        return;
    }
    if ctxt.is_null() || node.is_null() {
        return;
    }
    (*comp).numdata.doc = (*inst).doc;
    (*comp).numdata.node = inst;
    xsltNumberFormat(ctxt, &mut (*comp).numdata, node);
}

#[cfg(test)]
mod tests {
    use super::scan_int;
    use crate::libxml2::xslt::errors::capture_messages;
    use crate::libxml2::xslt::php_run::{run, Want};

    /// The head of each table case's stylesheet, open for the body's
    /// namespace declarations.
    const HEAD: &str =
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform""#;

    #[test]
    /// xsl:number as php8.5 numbers and formats, with its messages: levels,
    /// count and from, node types, value, the format tokens, grouping, the
    /// places an xsl:number can be, and the compile and runtime errors.
    fn numbers_as_php85() {
        for (i, (body, src, want, messages)) in TABLE.iter().enumerate() {
            let xsl = format!("{HEAD}{body}</xsl:stylesheet>");
            // SAFETY: run makes and frees everything it uses.
            let (got, said) = capture_messages(|| unsafe { run(&xsl, src) });
            assert_eq!(&got, want, "case {i}: {body}");
            let said: Vec<&str> = said
                .iter()
                .map(|m| m.strip_suffix('\n').unwrap_or(m))
                .collect();
            assert_eq!(&said, messages, "case {i}: {body}");
        }
    }

    include!("table.rs");

    #[test]
    /// grouping-size is read with sscanf's "%d", as glibc reads it (the
    /// values are a C program's).
    fn grouping_size_reads_as_sscanf_d() {
        for (text, want) in [
            ("3", Some(3)),
            ("  +4x", Some(4)),
            ("-2", Some(-2)),
            ("\t07", Some(7)),
            ("x3", None),
            ("", None),
            ("- 3", None),
            ("99999999999", Some(1_215_752_191)),
            ("99999999999999999999", Some(-1)),
            ("-99999999999999999999", Some(0)),
            ("-9223372036854775807", Some(1)),
            ("9223372036854775808", Some(-1)),
            ("2147483648", Some(-2_147_483_648)),
            ("-2147483649", Some(2_147_483_647)),
        ] {
            assert_eq!(scan_int(text.as_bytes()), want, "{text:?}");
        }
    }
}
