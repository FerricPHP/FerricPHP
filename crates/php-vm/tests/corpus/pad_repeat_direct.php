<?php
$s = "hello world";
for ($i = 0; $i < 3; $i++) {
    var_dump(str_pad($s, 20));
    var_dump(str_pad($s, 20, "ab", STR_PAD_LEFT));
    var_dump(str_pad($s, 21, "xyz", STR_PAD_BOTH));
    var_dump(str_pad("a", 5, "-", STR_PAD_BOTH));
    var_dump(str_pad("a", 200, "-=", STR_PAD_BOTH));
    var_dump(str_pad($s, 3));
    var_dump(str_pad("é", 6, "ü"));
    var_dump(str_repeat("ab", 10));
    var_dump(str_repeat("x", 7));
    var_dump(str_repeat("abc", 5));
    var_dump(str_repeat("é", 4));
    var_dump(str_repeat("abc", 85));
    var_dump(str_repeat("", 5));
    var_dump(strpos($s, "o"), strpos($s, "world"), strpos($s, "z"), strpos("", ""));
}
try { str_pad("a", 5, ""); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
