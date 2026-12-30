<?php
// The functions that go by the characters of a text, for texts that aren't
// UTF-8: SQLite takes a byte from 0xC0 on and all continuation bytes after it
// for one character, and any other byte for one.
$db = new SQLite3(':memory:');
$texts = ["\xe9", "caf\xe9", "\x80\x80a", "\xe9\x80\x80\x80a", "\xc3\x28", "\xff\xe9", "\xf0\x9f\x98", "a\u{1f600}\xe9b", "\u{F00E9}\xe9", "\u{F0100}x", "Z\xfcrich \xe4 ", "\xed\xa0\x80", "\u{e9}", "plain"];
$x = fn(string $s): string => "CAST(X'" . bin2hex($s) . "' AS TEXT)";
$say = function (string $what, array $columns) use ($db): void {
    $row = $db->querySingle('SELECT ' . implode(', ', $columns), true);
    echo "  $what: ", implode(' ', array_map(fn($v) => $v ?? 'NULL', $row ?: [$db->lastErrorMsg()])), "\n";
};
foreach ($texts as $text) {
    echo bin2hex($text), "\n";
    $all = [];
    foreach ([-4, -3, -2, -1, 0, 1, 2, 3, 4] as $from) {
        $all[] = "hex(substr({$x($text)}, $from)) || ','";
        foreach ([-3, -1, 0, 1, 2, 9] as $length) {
            $all[] = "hex(substr({$x($text)}, $from, $length)) || '.'";
        }
    }
    $say('substr', array_map(fn($sql, $i) => "$sql AS c$i", $all, array_keys($all)));
    foreach (['length' => fn($o) => "length({$x($text . $o)}) || '.' || coalesce(unicode({$x($o . $text)}), 'NULL')", 'replace' => fn($o) => "hex(replace({$x($text . $text)}, {$x($o)}, {$x("<\xe9>")})) || '.' || hex(replace({$x($o . $text)}, {$x("\xe9")}, 'e'))", 'instr' => fn($o) => "instr({$x($text)}, {$x($o)})", 'in' => fn($o) => "instr({$x($o)}, {$x($text)})",
        'trim' => fn($o) => "hex(trim({$x($text)}, {$x($o)})) || '.' || hex(ltrim({$x($text)}, {$x($o)})) || '.' || hex(rtrim({$x($text)}, {$x($o)}))",
        'LIKE' => fn($o) => "{$x($text)} LIKE {$x($o)} || {$x($text)} LIKE {$x("%$o")} || {$x($text)} LIKE {$x("$o%")} || {$x($text)} LIKE {$x("_$o%")}",
        'ESCAPE' => fn($o) => "{$x($text)} LIKE {$x("%\xe9$o%")} ESCAPE {$x("\xe9")}",
        'GLOB' => fn($o) => "{$x($text)} GLOB {$x("*$o*")} || {$x($text)} GLOB {$x("*[$o]*")} || {$x($text)} GLOB {$x("?[^$o]*")} || {$x($text)} GLOB {$x("*[\x80-$o]")}",
        'order' => fn($o) => "({$x($text)} < {$x($o)}) || ({$x($text)} = {$x($o)}) || ({$x($text)} < {$x($o)} COLLATE NOCASE) || ({$x("$text ")} = {$x($text)} COLLATE RTRIM)",
        'joined' => fn($o) => "hex({$x($text)} || {$x($o)}) || length({$x($text)} || {$x($o)}) || ({$x($text)} || {$x($o)} = {$x($text . $o)}) || hex(upper({$x($text)}))"] as $what => $sql) {
        $all = [];
        foreach ([...$texts, "\x80", "a", "\u{fffd}", ''] as $i => $other) {
            $all[] = "{$sql($other)} AS c$i";
        }
        $say($what, $all);
    }
}
foreach (["'\u{F00E9}'", "'a\u{F0100}'", "'\u{F00E9}\xe9'", "'it''s \u{F0100}\u{F0080}'"] as $literal) {
    $say('literal', ["hex($literal) || length($literal) AS a", "$literal = {$x(str_replace("''", "'", substr($literal, 1, -1)))} AS b"]);
}
