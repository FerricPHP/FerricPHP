// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Whether a string function returns a new string or one of its
//! arguments, as `debug_zval_dump()` shows in the refcount. C returns the
//! argument itself (`zend_string_copy`, `RETURN_STR_COPY`) only where its
//! code says so: `mb_trim` with nothing trimmed, `mb_ucfirst` with the
//! first character unchanged, `mb_strimwidth` when the input fits (or the
//! marker, when the marker alone is too wide), `addslashes` with nothing to
//! escape. Everything else here builds a new string even when no byte
//! changes. Each function is called directly, by name and through
//! `call_user_func()`.
//!
//! Expected: `/usr/bin/php8.5`, except `str_repeat($a, 1)` and
//! `htmlspecialchars($a)`, which php-src master shares
//! (`RETURN_STR_COPY` for one repetition; `escape_html_entities` with
//! nothing to encode) where 8.5 builds a new string.

use std::process::Command;

const SCRIPT: &str = r#"<?php
function mk($s) { $r = ''; for ($i = 0; $i < strlen($s); $i++) { $r .= $s[$i]; } return $r; }
$a = mk('hellohello'); $H = mk('Hellohello'); $m = mk('..........');
// The result's refcount in the dump: 2 for a new string (the parameter
// and the dump's argument), 3 when an argument's variable holds it too.
function kind($r) { ob_start(); debug_zval_dump($r); preg_match('/refcount\((\d+)\)/', ob_get_clean(), $c);
    return match ((int) $c[1]) { 2 => 'new', 3 => 'shared', default => $c[1] }; }
echo 'basename($a): ', kind(basename($a)), ' ', kind(('basename')($a)), ' ', kind(call_user_func('basename', $a)), "\n";
echo 'basename($a, \'x\'): ', kind(basename($a, 'x')), ' ', kind(('basename')($a, 'x')), ' ', kind(call_user_func('basename', $a, 'x')), "\n";
echo 'hebrev($a): ', kind(hebrev($a)), ' ', kind(('hebrev')($a)), ' ', kind(call_user_func('hebrev', $a)), "\n";
echo 'mb_convert_kana($a): ', kind(mb_convert_kana($a)), ' ', kind(('mb_convert_kana')($a)), ' ', kind(call_user_func('mb_convert_kana', $a)), "\n";
echo 'mb_decode_mimeheader($a): ', kind(mb_decode_mimeheader($a)), ' ', kind(('mb_decode_mimeheader')($a)), ' ', kind(call_user_func('mb_decode_mimeheader', $a)), "\n";
echo 'mb_convert_encoding($a, \'UTF-8\'): ', kind(mb_convert_encoding($a, 'UTF-8')), ' ', kind(('mb_convert_encoding')($a, 'UTF-8')), ' ', kind(call_user_func('mb_convert_encoding', $a, 'UTF-8')), "\n";
echo 'mb_substr($a, 0): ', kind(mb_substr($a, 0)), ' ', kind(('mb_substr')($a, 0)), ' ', kind(call_user_func('mb_substr', $a, 0)), "\n";
echo 'mb_strcut($a, 0): ', kind(mb_strcut($a, 0)), ' ', kind(('mb_strcut')($a, 0)), ' ', kind(call_user_func('mb_strcut', $a, 0)), "\n";
echo 'mb_strstr($a, \'h\'): ', kind(mb_strstr($a, 'h')), ' ', kind(('mb_strstr')($a, 'h')), ' ', kind(call_user_func('mb_strstr', $a, 'h')), "\n";
echo 'quoted_printable_decode($a): ', kind(quoted_printable_decode($a)), ' ', kind(('quoted_printable_decode')($a)), ' ', kind(call_user_func('quoted_printable_decode', $a)), "\n";
echo 'rawurlencode($a): ', kind(rawurlencode($a)), ' ', kind(('rawurlencode')($a)), ' ', kind(call_user_func('rawurlencode', $a)), "\n";
echo 'urlencode($a): ', kind(urlencode($a)), ' ', kind(('urlencode')($a)), ' ', kind(call_user_func('urlencode', $a)), "\n";
echo 'sprintf($a): ', kind(sprintf($a)), ' ', kind(('sprintf')($a)), ' ', kind(call_user_func('sprintf', $a)), "\n";
echo 'vsprintf($a, []): ', kind(vsprintf($a, [])), ' ', kind(('vsprintf')($a, [])), ' ', kind(call_user_func('vsprintf', $a, [])), "\n";
echo 'strip_tags($a): ', kind(strip_tags($a)), ' ', kind(('strip_tags')($a)), ' ', kind(call_user_func('strip_tags', $a)), "\n";
echo 'stripcslashes($a): ', kind(stripcslashes($a)), ' ', kind(('stripcslashes')($a)), ' ', kind(call_user_func('stripcslashes', $a)), "\n";
echo 'stripslashes($a): ', kind(stripslashes($a)), ' ', kind(('stripslashes')($a)), ' ', kind(call_user_func('stripslashes', $a)), "\n";
echo 'addcslashes($a, \'z\'): ', kind(addcslashes($a, 'z')), ' ', kind(('addcslashes')($a, 'z')), ' ', kind(call_user_func('addcslashes', $a, 'z')), "\n";
echo 'strstr($a, \'h\'): ', kind(strstr($a, 'h')), ' ', kind(('strstr')($a, 'h')), ' ', kind(call_user_func('strstr', $a, 'h')), "\n";
echo 'strchr($a, \'h\'): ', kind(strchr($a, 'h')), ' ', kind(('strchr')($a, 'h')), ' ', kind(call_user_func('strchr', $a, 'h')), "\n";
echo 'stristr($a, \'H\'): ', kind(stristr($a, 'H')), ' ', kind(('stristr')($a, 'H')), ' ', kind(call_user_func('stristr', $a, 'H')), "\n";
echo 'strpbrk($a, \'h\'): ', kind(strpbrk($a, 'h')), ' ', kind(('strpbrk')($a, 'h')), ' ', kind(call_user_func('strpbrk', $a, 'h')), "\n";
echo 'mb_lcfirst($a): ', kind(mb_lcfirst($a)), ' ', kind(('mb_lcfirst')($a)), ' ', kind(call_user_func('mb_lcfirst', $a)), "\n";
echo 'mb_ucfirst($H): ', kind(mb_ucfirst($H)), ' ', kind(('mb_ucfirst')($H)), ' ', kind(call_user_func('mb_ucfirst', $H)), "\n";
echo 'mb_trim($a): ', kind(mb_trim($a)), ' ', kind(('mb_trim')($a)), ' ', kind(call_user_func('mb_trim', $a)), "\n";
echo 'mb_ltrim($a): ', kind(mb_ltrim($a)), ' ', kind(('mb_ltrim')($a)), ' ', kind(call_user_func('mb_ltrim', $a)), "\n";
echo 'mb_rtrim($a, \'z\'): ', kind(mb_rtrim($a, 'z')), ' ', kind(('mb_rtrim')($a, 'z')), ' ', kind(call_user_func('mb_rtrim', $a, 'z')), "\n";
echo 'mb_strimwidth($a, 0, 100): ', kind(mb_strimwidth($a, 0, 100)), ' ', kind(('mb_strimwidth')($a, 0, 100)), ' ', kind(call_user_func('mb_strimwidth', $a, 0, 100)), "\n";
echo 'mb_strimwidth($a, 0, 5, $m): ', kind(mb_strimwidth($a, 0, 5, $m)), ' ', kind(('mb_strimwidth')($a, 0, 5, $m)), ' ', kind(call_user_func('mb_strimwidth', $a, 0, 5, $m)), "\n";
echo 'filter_var($a, FILTER_SANITIZE_ADD_SLASHES): ', kind(filter_var($a, FILTER_SANITIZE_ADD_SLASHES)), ' ', kind(('filter_var')($a, FILTER_SANITIZE_ADD_SLASHES)), ' ', kind(call_user_func('filter_var', $a, FILTER_SANITIZE_ADD_SLASHES)), "\n";
echo 'addslashes($a): ', kind(addslashes($a)), ' ', kind(('addslashes')($a)), ' ', kind(call_user_func('addslashes', $a)), "\n";
echo 'addcslashes($a, \'\'): ', kind(addcslashes($a, '')), ' ', kind(('addcslashes')($a, '')), ' ', kind(call_user_func('addcslashes', $a, '')), "\n";
echo 'str_repeat($a, 1): ', kind(str_repeat($a, 1)), ' ', kind(('str_repeat')($a, 1)), ' ', kind(call_user_func('str_repeat', $a, 1)), "\n";
echo 'htmlspecialchars($a): ', kind(htmlspecialchars($a)), ' ', kind(('htmlspecialchars')($a)), ' ', kind(call_user_func('htmlspecialchars', $a)), "\n";
"#;

const EXPECTED: &str = "\
basename($a): new new new
basename($a, 'x'): new new new
hebrev($a): new new new
mb_convert_kana($a): new new new
mb_decode_mimeheader($a): new new new
mb_convert_encoding($a, 'UTF-8'): new new new
mb_substr($a, 0): new new new
mb_strcut($a, 0): new new new
mb_strstr($a, 'h'): new new new
quoted_printable_decode($a): new new new
rawurlencode($a): new new new
urlencode($a): new new new
sprintf($a): new new new
vsprintf($a, []): new new new
strip_tags($a): new new new
stripcslashes($a): new new new
stripslashes($a): new new new
addcslashes($a, 'z'): new new new
strstr($a, 'h'): new new new
strchr($a, 'h'): new new new
stristr($a, 'H'): new new new
strpbrk($a, 'h'): new new new
mb_lcfirst($a): shared shared shared
mb_ucfirst($H): shared shared shared
mb_trim($a): shared shared shared
mb_ltrim($a): shared shared shared
mb_rtrim($a, 'z'): shared shared shared
mb_strimwidth($a, 0, 100): shared shared shared
mb_strimwidth($a, 0, 5, $m): shared shared shared
filter_var($a, FILTER_SANITIZE_ADD_SLASHES): shared shared shared
addslashes($a): shared shared shared
addcslashes($a, ''): shared shared shared
str_repeat($a, 1): shared shared shared
htmlspecialchars($a): shared shared shared
";

#[test]
fn string_functions_share_their_argument_only_where_c_does() {
    let path = std::env::temp_dir().join(format!("string-sharing-{}.php", std::process::id()));
    std::fs::write(&path, SCRIPT).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        EXPECTED,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
