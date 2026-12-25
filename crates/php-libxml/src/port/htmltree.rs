// Derived from libxml2 2.9.14 HTMLtree.c. Similarity metric to original: 8%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! `htmlGetMetaEncoding`: the charset a document's
//! `<meta http-equiv="Content-Type" content="...; charset=...">` names,
//! which `DOMDocument::saveHTMLFile()` writes the file in.
//!
//! Element names are matched exactly (`html`, `head`, `meta`), attribute
//! names and the `Content-Type` value without regard to ASCII case, and
//! only attributes whose one child is a text node count. The `charset=`
//! search tries the spellings `charset`, `Charset` and `CHARSET`, then the
//! same with a space before `=`, and returns the rest of the attribute
//! after any spaces and tabs.

/// `XML_ELEMENT_NODE`.
const ELEMENT: i32 = 1;

/// What `htmlGetMetaEncoding` reads of a node, whose strings live for
/// `'a` (the tree's lifetime).
pub trait MetaNode<'a>: Sized {
    /// `node->type`.
    fn node_type(&self) -> i32;
    /// `node->name`.
    fn name(&self) -> Option<&'a [u8]>;
    /// `node->children`.
    fn children(&self) -> Option<Self>;
    /// `node->next`.
    fn next(&self) -> Option<Self>;
    /// The attributes whose only child is a text node, in order: the
    /// name and that node's content (`None` when NULL).
    fn text_attributes(&self) -> Vec<(&'a [u8], Option<&'a [u8]>)>;
}

/// The first of `cur` and its following siblings that is an element named
/// one of `names`, and which name.
fn scan<'a, N: MetaNode<'a>>(mut cur: Option<N>, names: &[&[u8]]) -> Option<(usize, N)> {
    while let Some(c) = cur {
        if c.node_type() == ELEMENT {
            if let Some(name) = c.name() {
                if let Some(i) = names.iter().position(|n| *n == name) {
                    return Some((i, c));
                }
            }
        }
        cur = c.next();
    }
    None
}

/// The `content` of the first `meta` at or after `cur` that also has
/// `http-equiv="Content-Type"`.
fn meta_content<'a, N: MetaNode<'a>>(mut cur: Option<N>) -> Option<&'a [u8]> {
    while let Some(c) = cur {
        if c.node_type() == ELEMENT && c.name() == Some(b"meta") {
            let mut http = false;
            let mut content = None;
            for (name, value) in c.text_attributes() {
                if name.eq_ignore_ascii_case(b"http-equiv")
                    && value.is_some_and(|v| v.eq_ignore_ascii_case(b"Content-Type"))
                {
                    http = true;
                } else if value.is_some() && name.eq_ignore_ascii_case(b"content") {
                    content = value;
                }
                if let (true, Some(content)) = (http, content) {
                    return Some(content);
                }
            }
        }
        cur = c.next();
    }
    None
}

/// `xmlStrstr`: where `needle` starts in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `htmlGetMetaEncoding(doc)`, given the document's first child: the end
/// of the `content` attribute's text, as C returns a pointer into it.
#[must_use]
pub fn get_meta_encoding<'a, N: MetaNode<'a>>(first: Option<N>) -> Option<&'a [u8]> {
    let meta_from = match scan(first, &[b"html", b"head", b"meta"])? {
        (0, html) => match scan(html.children(), &[b"head", b"meta"])? {
            (0, head) => head.children(),
            (_, meta) => Some(meta),
        },
        (1, head) => head.children(),
        (_, meta) => Some(meta),
    };
    let content = meta_content(meta_from)?;
    let spellings: [(&[u8], usize); 6] = [
        (b"charset=", 8),
        (b"Charset=", 8),
        (b"CHARSET=", 8),
        (b"charset =", 9),
        (b"Charset =", 9),
        (b"CHARSET =", 9),
    ];
    let start = spellings
        .iter()
        .find_map(|&(s, skip)| find(content, s).map(|at| at + skip))?;
    let rest = &content[start..];
    let blanks = rest
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    Some(&rest[blanks..])
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use crate::raw::htmltree_oracle as c;

    fn next(seed: &mut u64, n: usize) -> usize {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((*seed >> 33) % n as u64).unwrap_or(0)
    }

    fn meta(seed: &mut u64) -> String {
        let names = [
            "http-equiv",
            "HTTP-EQUIV",
            "content",
            "Content",
            "name",
            "charset",
        ];
        let values = [
            "Content-Type",
            "content-type",
            "text/html; charset=iso-8859-1",
            "text/html; Charset = \t koi8-r",
            "text/html; CHARSET=",
            "text/html",
            "a&amp;b; charset=x",
            "&e; charset=y",
            "",
        ];
        let mut out = String::from("<meta");
        if next(seed, 2) == 0 {
            // A declaration that may work: http-equiv and content, in
            // either order and any case, among other attributes.
            let http = format!(" {}=\"{}\"", names[next(seed, 2)], values[next(seed, 2)]);
            let content = format!(
                " {}=\"{}\"",
                names[2 + next(seed, 2)],
                values[2 + next(seed, 6)]
            );
            if next(seed, 2) == 0 {
                out.push_str(&http);
                out.push_str(&content);
            } else {
                out.push_str(&content);
                out.push_str(&http);
            }
            if next(seed, 3) == 0 {
                out.push_str(" name=\"n\"");
            }
        } else {
            let mut used = Vec::new();
            for _ in 0..next(seed, 4) {
                let name = names[next(seed, names.len())];
                if !used.contains(&name) {
                    used.push(name);
                    let _ = write!(out, " {name}=\"{}\"", values[next(seed, values.len())]);
                }
            }
        }
        out.push_str("/>");
        out
    }

    fn element(seed: &mut u64, depth: usize) -> String {
        let names = ["html", "html", "head", "head", "meta", "HTML", "body", "p"];
        if depth > 0 && next(seed, 3) == 0 {
            return meta(seed);
        }
        let name = names[next(seed, names.len())];
        if name == "meta" {
            return meta(seed);
        }
        let mut out = format!("<{name}>");
        if depth < 3 {
            for _ in 0..next(seed, 4) {
                match next(seed, 5) {
                    0 => out.push_str("text"),
                    1 => out.push_str("<!--c-->"),
                    _ => out.push_str(&element(seed, depth + 1)),
                }
            }
        }
        let _ = write!(out, "</{name}>");
        out
    }

    #[test]
    fn meta_encoding_matches_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        let mut seed = 11;
        let mut found = 0;
        for _ in 0..3_000 {
            let doc = format!(
                "<!DOCTYPE x [<!ENTITY e \"v\">]>{}{}",
                if next(&mut seed, 2) == 0 {
                    "<!--top-->"
                } else {
                    ""
                },
                element(&mut seed, 0)
            );
            let (want, got) = c::meta_encoding(doc.as_bytes());
            assert_eq!(got, want, "in {doc}");
            found += usize::from(want.is_some());
        }
        assert!(found > 50, "only {found} documents named a charset");
    }
}
