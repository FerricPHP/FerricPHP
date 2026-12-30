<?php
// Strings and arrays that grow beside one another, each step a block of whole
// pages: what they hold and what memory_get_usage() says of them.
function grown(int $n, int $step): array {
    $s = array_fill(0, $n, '');
    for ($i = 0; $i < 60; $i++) {
        foreach ($s as $k => &$v) {
            $v .= str_repeat(chr(65 + ($i + $k) % 26), $step + $k * 100);
        }
        unset($v);
        if ($i % 20 === 19) {
            $s[$i % $n] = substr($s[$i % $n], 0, 5000);
        }
    }
    return $s;
}
function kept(array $s): string {
    return md5(implode('|', array_map(fn($v) => strlen($v) . md5($v), $s)));
}
function pages(int $bytes): int {
    return intdiv($bytes, 4096);
}
kept(grown(2, 10));
$start = memory_get_usage();
foreach ([[3, 700], [8, 1500], [20, 9000], [2, 40000]] as [$n, $step]) {
    $s = grown($n, $step);
    echo kept($s), ' ', pages(memory_get_usage() - $start), "\n";
    unset($s);
}
echo 'left: ', pages(memory_get_usage() - $start), "\n";

$sizes = [4095, 4096, 8192, 100000, 1000000, 2093056, 2097152, 5000000];
foreach ($sizes as $size) {
    $before = memory_get_usage();
    $a = str_repeat('x', $size - 32);
    $one = memory_get_usage() - $before;
    $a .= 'yyyyyyyy';
    $two = memory_get_usage() - $before;
    $a .= $a;
    $three = memory_get_usage() - $before;
    echo $size, ': ', pages($one), ' ', pages($two), ' ', pages($three), ' ', md5($a), "\n";
    unset($a);
}
$list = [];
$steps = [];
$before = memory_get_usage();
for ($i = 0; $i < 70000; $i++) {
    $list[] = $i;
    $now = pages(memory_get_usage() - $before);
    if ($now !== end($steps)) {
        $steps[] = $now;
    }
}
echo json_encode($steps), ' ', array_sum($list), "\n";
unset($list, $steps);
memory_reset_peak_usage();
$before = memory_get_peak_usage();
$s = grown(4, 5000);
echo 'peak: ', pages(memory_get_peak_usage() - $before), "\n";
