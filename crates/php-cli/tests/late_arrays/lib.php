<?php
function int_match($v) { return match ($v) { 1 => "one", 2 => "two", 3 => "three", 7 => "seven", default => "other" }; }
function string_match($v) { return match ($v) { "a" => "A", "bb" => "BB", "1" => "string 1", default => "-" }; }
function mixed_match($v) { return match ($v) { 1 => "int", "1" => "string", null => "null", default => "-" }; }
function int_switch($v) { switch ($v) { case 1: return "s1"; case 2: return "s2"; case 3: return "s3"; case 4: return "s4"; case 7: return "s7"; case 900: return "s900"; default: return "s"; } }
function string_switch($v) { switch ($v) { case "a": return "sa"; case "bb": return "sbb"; case "ccc": return "sccc"; default: return "s-"; } }
function lists() {
    return [
        "list" => [1, 2, 3], "holes" => [1 => "a", 2 => "b", 5 => "c"], "far" => [100 => "x"], "back" => [3 => "x", 1 => "y"],
        "negative" => [-3 => "x", "y"], "strings" => ["k" => 1, 2, "l" => [1 => 2, 3 => [4 => 5]]], "empty" => [], "last" => [PHP_INT_MAX => 1],
        "spread" => [...[1, 2], ...["k" => 3]], "long string in an array" => ["a string that is longer than a word, not a name"],
    ];
}
function defaults(array $x = [2 => [1 => "d"], 3 => 1.5]) { static $s = [1 => 1, 2 => 2]; $s[] = count($x); return [$x, $s]; }
class Holder { const B = [1 => self::class, 2 => [2 => 3]]; public $a = [5 => 1, 6 => 2]; static function made() { return self::B + [9 => 9]; } }
