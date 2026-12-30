<?php
// Each process goes on by itself with the blocks both had at the fork.
$s = [];
for ($i = 0; $i < 40; $i++) {
    $s[$i] = str_repeat(chr(65 + $i % 26), 5000 + $i * 20000);
}
function goes_on(array $s, int $odd, string $c): string {
    for ($round = 0; $round < 5; $round++) {
        foreach ($s as $i => &$v) {
            if ($i % 2 === $odd) {
                $v = substr($v, 0, 4000 + $i);
            } else {
                $v .= str_repeat($c, 7000);
            }
        }
        unset($v);
    }
    return md5(implode('|', array_map('md5', $s)));
}
$file = tempnam(sys_get_temp_dir(), 'large');
$pids = [];
for ($k = 0; $k < 3; $k++) {
    $pid = pcntl_fork();
    if ($pid === 0) {
        file_put_contents($file, "child $k " . goes_on($s, $k % 2, (string) $k) . "\n", FILE_APPEND | LOCK_EX);
        exit(0);
    }
    $pids[] = $pid;
}
echo 'parent ', goes_on($s, 1, 'p'), "\n";
foreach ($pids as $pid) {
    pcntl_waitpid($pid, $status);
    echo pcntl_wifexited($status) ? pcntl_wexitstatus($status) : 'killed', "\n";
}
$lines = file($file);
sort($lines);
echo implode('', $lines), md5(implode('', $s)), "\n";
unlink($file);
