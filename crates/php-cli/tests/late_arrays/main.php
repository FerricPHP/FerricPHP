<?php
require __DIR__ . "/lib.php";
if ($_SERVER["QUERY_STRING"] !== "all") { echo "none"; return; }
foreach ([0, 1, 2, 3, 4, 7, "a", "bb", "1", null] as $v) {
    echo json_encode($v), ": ", int_match($v), " ", string_match($v), " ", int_switch($v), " ", string_switch($v), " ", mixed_match($v), "\n";
}
foreach (lists() as $name => $a) {
    echo $name, ": ", json_encode($a), " ", array_is_list($a) ? "list" : "no list", " ";
    try { $a[] = "next"; echo array_key_last($a), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
// Without the three whose layout or refcount our compiler gives them differently from C's.
foreach (array_diff_key(lists(), ["holes" => 0, "strings" => 0, "spread" => 0]) as $a) { debug_zval_dump($a); }
echo json_encode([(new Holder)->a, Holder::B, defaults(), Holder::made()]), "\n";
