<?php
// A list with holes that becomes a hash (zend_hash_packed_to_hash) loses its
// holes: array_rand(), which counts them, and an internal pointer past the end
// show it.
function rnd($a) { $o = []; mt_srand(5); for ($i = 0; $i < 12; $i++) $o[] = array_rand($a); return implode(',', $o); }
function at($a) { return var_export(key($a), true); }
$a = [4 => 0, 3 => 2, 2 => 4, 1 => 1]; end($a); next($a); $a[] = 1; echo '1 ', at($a), "\n";
$a = []; for ($i = 0; $i < 4; $i++) $a[4 - $i] = $i; end($a); next($a); echo '2 ', at($a); $a[] = 1; echo ' ', at($a), "\n";
$a = []; for ($i = 0; $i < 4; $i++) $a[4 - $i] = $i; end($a); next($a); array_push($a, 1, 2, 3); echo '3 ', at($a), "\n";
$a = []; for ($i = 0; $i < 4; $i++) $a[4 - $i] = $i; end($a); next($a); array_push($a, 1, 2, 3); $b = $a; $b[] = 1; echo '3b ', at($a), at($b), "\n";
$a = []; for ($i = 0; $i < 4; $i++) $a[4 - $i] = $i; end($a); next($a); next($a); $a[] = 1; echo '4 ', at($a), "\n";
$a = range(0, 14); unset($a[3], $a[1]); $a['f'] = 1; unset($a[7]); echo '5 ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[1]); $a['f'] = 1; unset($a[7]); $b = $a; $b[] = 1; echo '6 ', rnd($a), ' ', rnd($b), "\n";
$a = range(0, 14); foreach ($a as $k => &$e) { if ($k == 3 || $k == 8) unset($a[$k]); if ($k == 9) $a['f'] = 1; } unset($e); echo '7 ', rnd($a), "\n";
$a = range(0, 17); unset($a[3], $a[1], $a[15]); $a['f'] = 1; echo '8 ', rnd($a), "\n";
$a = range(0, 17); unset($a[3], $a[1], $a[15]); $a['f'] = 1; unset($a[4]); echo '9 ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[7], $a[14]); $a[] = 1; echo '10 ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[7]); $a[40] = 1; echo '11 ', rnd($a), "\n"; unset($a[9]); echo '12 ', rnd($a), "\n";
$a = range(0, 14); unset($a[7]); $q = new ArrayObject($a); $q[] = 3; $b = $q->getArrayCopy(); $b['m'] = 1; echo '13 ', rnd($b), "\n";
$a = range(0, 14); unset($a[7]); $b = $a; $b['m'] = 1; echo '14 ', rnd($b), "\n";
$a = range(0, 14); unset($a[7]); $q = new ArrayObject($a); $b = $q->getArrayCopy(); echo '15 ', rnd($b), "\n";
$a = range(0, 14); unset($a[7]); $a['more'] = 1; echo '16 ', rnd($a), "\n"; $q = new ArrayObject($a); unset($q[2]); $b = $q->getArrayCopy(); echo '17 ', rnd($b), "\n";
$a = range(0, 13); unset($a[7]); $a['more'] = 1; echo '18 ', rnd($a), "\n"; $a = range(0, 15); unset($a[7]); $a['more'] = 1; echo '19 ', rnd($a), "\n";  $a = range(0, 7); unset($a[7], $a[2]); $a['more'] = 1; echo '20 ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[7], $a[9], $a[10], $a[11], $a[13], $a[12], $a[8]); end($a); next($a); $a[30] = 1; echo '21 ', at($a), ' ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[7]); end($a); next($a); $a['k'] = 1; echo '22 ', at($a), ' ', rnd($a), "\n";
$a = range(0, 14); unset($a[3], $a[7]); foreach ($a as $k => &$e) { if ($k == 9) { $a['k'] = 1; unset($a[10]); } echo $k, ','; } unset($e); echo '23 ', at($a), ' ', rnd($a), "\n";
$a = [5 => 1]; $a[3] = 2; $a[4] = 3; end($a); next($a); $a[] = 1; echo '24 ', at($a), ' ', rnd($a), "\n";
$a = range(0, 15); for ($i = 2; $i < 12; $i++) unset($a[$i]); $a['k'] = 1; unset($a[13]); for ($i = 0; $i < 9; $i++) $a["m$i"] = 1; echo '25 ', rnd($a), "\n";
$a = range(0, 15); for ($i = 2; $i < 12; $i++) unset($a[$i]); $a[99] = 1; unset($a[13]); for ($i = 0; $i < 9; $i++) $a["m$i"] = 1; echo '26 ', rnd($a), "\n";
$a = range(0, 15); for ($i = 2; $i < 12; $i++) unset($a[$i]); $a[5] = 1; unset($a[13]); for ($i = 0; $i < 9; $i++) $a["m$i"] = 1; echo '27 ', rnd($a), "\n";
$a = [1, 2]; unset($a[0], $a[1]); $a['k'] = 1; echo '28 ', at($a), "\n";
$a = range(0, 15); unset($a[2], $a[7]); foreach ($a as $k => &$e) { if ($k === 6) { $a['k'] = 1; } if ($k === 15) { unset($a[1]); $a['l'] = 1; } echo $k, ','; } unset($e); echo '29 ', rnd($a), "\n";

// Keys counted down: a list with places left free, then a hash without them.
foreach ([2, 3, 4, 5, 7, 8, 9] as $n) {
    foreach ([0, 1, 2] as $gone) {
        $a = [];
        for ($i = $n; $i > 0; $i--) {
            $a[$i] = $i;
        }
        end($a);
        next($a);
        foreach (array_slice(array_keys($a), 0, $gone) as $k) {
            unset($a[$k]);
        }
        echo "from $n down, $gone gone:";
        for ($i = 0; $i < 6; $i++) {
            $a[] = $i;
            echo ' ', json_encode(key($a));
        }
        echo "\n";
    }
}

// The same array is shared, and an unset() that finds nothing separates it.
$a = [4, 1, 8];
unset($a[0]);
$a['more'] = 1;
$b = $a;
unset($b['none']);
$c = &$a['more'];
unset($c);
mt_srand(3);
for ($i = 0; $i < 12; $i++) {
    echo array_rand($a), ' ';
}
echo "\n";

// array_fill() makes a hash unless the first key is below the number of elements.
foreach ([[0, 3], [1, 3], [2, 3], [3, 3], [2, 1], [-1, 3], [8, 9], [9, 9], [20, 21], [20, 9]] as [$from, $n]) {
    $a = array_fill($from, $n, 1);
    end($a);
    next($a);
    unset($a[$from]);
    $a['k'] = 1;
    $a['l'] = 1;
    $b = array_merge(array_fill($from, $n, 1), [1, 2, 3]);
    next($b);
    echo "fill $from $n: ", json_encode(key($a)), ' ', key($b) === key(array_values($b)) ? 'list' : 'hash', "\n";
}
