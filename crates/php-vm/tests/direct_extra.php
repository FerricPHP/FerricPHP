<?php
set_error_handler(function ($no, $msg) { echo "E: $msg\n"; return true; });
function t() {
    $s = "<a href=\"x\">T&C 'q' &amp; é</a>";
    var_dump(htmlspecialchars($s), htmlspecialchars("a&amp;b", ENT_QUOTES, null, false),
        htmlspecialchars("plain"), htmlspecialchars(""), htmlspecialchars("\xff"), htmlspecialchars("\xff", ENT_QUOTES));
    var_dump(htmlspecialchars_decode("&lt;b&gt; &amp;amp; &quot;&#039;"), htmlspecialchars_decode("none"));
    var_dump(ucfirst("abc"), lcfirst("ABC"), ucfirst(""), ucfirst("Éa"));
    var_dump(trim("  x  "), ltrim("xxay", "x"), rtrim("a\n"), trim("abc", "a..c"), trim("\0 a\t"));
    var_dump(str_pad("5", 3, "0", STR_PAD_LEFT), str_pad("ab", 7, "xyz", STR_PAD_BOTH),
        str_pad("abc", 2), str_pad("a", 4));
    var_dump(str_split("abcdef", 4), str_split("abc"), str_split(""), str_split("abc", 9));
    var_dump(levenshtein("", "abc"), levenshtein("kitten", "sitting"), levenshtein("a", "b", 2, 3, 4),
        similar_text("Hello", "World"), similar_text("", ""),
        version_compare("5.2", "5.10", "<"), version_compare("1.0rc1", "1.0"), version_compare("1", "1", null));
    foreach ([
        fn() => str_split("abc", 0),
        fn() => str_pad("a", 5, ""),
        fn() => str_pad("a", 5, "x", 7),
        fn() => version_compare("1", "2", "bogus"),
        fn() => trim("a", "z..a"),
        fn() => htmlspecialchars("a", ENT_QUOTES, "nope"),
    ] as $f) {
        try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
}
t(); t(); t();
