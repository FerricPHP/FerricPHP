// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `Dom\Node|string ...$nodes` methods read a string argument where it is
//! (`dom_sanity_check_node_list_types`, `ext/dom/parentnode/tree.c`), so a call that is refused
//! allocates nothing of the string's size. Two copies of it made
//! `ext/dom/tests/parentnode_childnode_too_long_text.phpt` hold 6 GiB instead of 2.
//! Expected: `/usr/bin/php8.5 -n -d extension=dom`.

use std::process::Command;

#[test]
fn a_refused_string_argument_is_not_copied() {
    let code = r#"
$dom = new DOMDocument;
$root = $dom->appendChild($dom->createElement('root'));
$e = $root->appendChild($dom->createElement('e'));
$str = str_repeat('X', 16 << 20);
foreach (['append', 'prepend', 'after', 'before', 'replaceWith', 'replaceChildren'] as $m) {
    memory_reset_peak_usage();
    $before = memory_get_usage();
    try {
        $e->$m('x', $str, 1);
    } catch (TypeError $x) {
        echo $x->getMessage(), ' ';
    }
    echo memory_get_peak_usage() - $before < 1 << 20 ? "none\n" : "copied\n";
}
$e->append('a', 'b', $dom->createElement('c'));
echo $dom->saveXML($root), "\n";
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    let mut want = String::new();
    for m in [
        "append",
        "prepend",
        "after",
        "before",
        "replaceWith",
        "replaceChildren",
    ] {
        want += &format!(
            "DOMElement::{m}(): Argument #3 must be of type DOMNode|string, int given none\n"
        );
    }
    want += "<root><e>ab<c/></e></root>\n";
    assert_eq!(String::from_utf8_lossy(&out.stdout), want);
    assert!(out.status.success(), "{:?}", out.status);
}
