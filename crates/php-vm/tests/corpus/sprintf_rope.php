<?php
class T { function __construct(public string $n) {} function __toString(): string { echo "[ts{$this->n}]"; return $this->n; } }
class W { function __toString(): string { echo "[w]"; return "w"; } }
function f($i, $s, $o, $a, $fl) {
    $r = [];
    $r[] = sprintf("%d-%s", $i, $s);
    $r[] = sprintf("%d", $s);
    $r[] = sprintf("%s", $i);
    $r[] = sprintf("%s", $fl);
    $r[] = sprintf("%s", null);
    $r[] = sprintf("%s", true);
    $r[] = sprintf("%d%%%s", $fl, $s);
    $r[] = sprintf("%s|%s|%s", $i, $fl, $s);
    $r[] = sprintf("%s %d", $o, $o instanceof T ? 5 : $fl);
    $r[] = sprintf("%s %s", $o, $o);
    $r[] = sprintf("%s %d", $o, $o);
    $r[] = sprintf("<%s>", $a);
    $r[] = sprintf("%d %s", $a, $s);
    $r[] = sprintf("%s-%s", $undef, $s);
    $r[] = sprintf("%s", $undef2);
    $r[] = sprintf("%d", $undef3);
    $r[] = sprintf("%5d", 3) . sprintf("%s", 1.5) . sprintf("x%sy", 2);
    return $r;
}
for ($k = 0; $k < 4; $k++) {
    var_dump(f($k, "str$k", new T("o$k"), [1], $k + 0.25));
}
var_dump(f(PHP_INT_MAX, "", new T("x"), [], -0.0));
try { f(1, "a", new W, [], 1.5); } catch (Throwable $e) { echo get_class($e), "\n"; }
