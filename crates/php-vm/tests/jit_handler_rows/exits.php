<?php
// Loops whose cold path runs an op the tape leaves to the interpreter
// (echo, return, a parameter receive): the trace leaves at that row.
function echo_cold($n) {
    $s = 0;
    for ($i = 1; $i <= $n; $i++) {
        $s += $i * 2;
        if ($i % 1000 == 0) { echo "tick $i $s\n"; }
    }
    return $s;
}
function return_cold($n) {
    $s = 0;
    for ($i = 1; $i <= $n; $i++) {
        $s += $i & 7;
        if ($s > 9000) { return [$i, $s]; }
    }
    return [-1, $s];
}
function echo_hot($n) {
    $s = 0;
    for ($i = 1; $i <= $n; $i++) {
        $s += $i;
        echo $s % 10;
    }
    echo "\n";
    return $s;
}
function echo_then_jump($n) {
    $c = 0;
    for ($i = 0; $i < $n; $i++) {
        if ($i % 700 == 0) { echo "a$i "; } else { $c++; }
        $c += 2;
    }
    echo "\n";
    return $c;
}
function float_div($n) {
    $f = 0.0;
    for ($i = 1; $i <= $n; $i++) {
        $f += $i / ($i + 3);
    }
    return round($f, 6);
}
function int_div($n) {
    $f = 0;
    for ($i = 1; $i <= $n; $i++) {
        $f += ($i * 4) / 2;
    }
    return $f;
}
function mixed_div($n) {
    $f = 1.5;
    for ($i = 0; $i < $n; $i++) {
        $f += ($i % 3 == 0 ? $i : $i + 1) / 2;
    }
    return $f;
}
var_dump(echo_cold(5000));
var_dump(return_cold(3000));
var_dump(echo_hot(3000));
var_dump(echo_then_jump(3000));
var_dump(float_div(3000));
var_dump(int_div(3000));
var_dump(mixed_div(3000));
