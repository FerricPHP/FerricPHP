<?php
// Loops over arrays and copies of them, whose elements are counted, numbers, references and holes in every place near the end.
function show(string $what, array $a): void { echo $what, ': ', json_encode($a), "\n"; }
function built(int $i): string { return str_repeat(chr(97 + $i % 26), 20 + $i % 3); }
foreach ([0, 1, 2, 3, 4, 5, 8, 9] as $n) {
    $list = $hash = [];
    for ($i = 0; $i < $n; $i++) {
        $v = match ($i % 4) { 0 => built($i), 1 => $i, 2 => [built($i), $i], 3 => $i / 2 };
        $list[] = $v;
        $hash[built($i) . $i] = $v;
    }
    foreach ([$list, $hash] as $a) {
        $c = $a;
        $c['new'] = 1;                       // the copy is a table of its own
        show("n=$n", $a);
        show('copy', $c);
        $out = [];
        foreach ($a as $k => $v) { $out[] = $k; $out[] = $v; $a[$k] = null; }   // written while it is walked
        show('walked', $out);
        show('after', $a);
        foreach ($c as $v) { $last = $v; }
        var_dump($last);
    }
}
// Holes at the start, in the middle and at the end.
foreach ([[0], [7], [3, 4], [0, 1, 2, 3, 4, 5, 6], range(0, 7)] as $gone) {
    $list = array_map('built', range(0, 7));
    $hash = array_combine(array_map(fn($i) => "k$i", range(0, 7)), $list);
    foreach ($gone as $g) { unset($list[$g], $hash["k$g"]); }
    foreach ([$list, $hash] as $a) {
        $c = $a; $c[] = 'x';
        show('holes', array_map('strlen', $c));
        foreach ($a as $k => $v) { echo $k, '=', $v, ' '; }
        echo "\n";
    }
}
// References: one alone is copied as its value, a shared one stays a reference.
$x = built(3); $y = built(4);
$a = ['p' => built(1), 'q' => &$x, 'r' => 5, 's' => &$y, 't' => built(2)];
unset($y);
$b = $a; $b['z'] = 0; $b['q'] = 'through'; $b['s'] = 'apart';
show('a', $a); show('b', $b); echo $x, "\n";
// An array that holds itself through a reference.
$r = [built(5), 1]; $r[] = &$r; $s = $r; $s[] = 2; echo count($s), count($s[2]), "\n";
unset($r[2], $s[2]);
