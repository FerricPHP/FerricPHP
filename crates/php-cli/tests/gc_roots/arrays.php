<?php
// The array a reference holds is a possible root, not the reference: it is one
// root, whoever lets go of it, and its slot is free when it goes.
function roots(string $what, callable $f): void {
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $f();
    echo $what, ': ', gc_status()['roots'] - $before, "\n";
}
function one($x = null) { return 1; }

roots('a global array', function () { global $list; $list = [one(), 2]; });
roots('a global array and a copy', function () { global $list; $list = [one(), 2]; $copy = $list; });
roots('a global array replaced', function () { global $list; $list = [one(), 2]; $copy = $list; $copy = 1; $list = []; });
roots('the reference goes, the array stays', function () { $a = [one(), 2]; $r = &$a; unset($r); $GLOBALS['kept'] = $a; });

// Its place in the buffer is free when the array goes: the next root takes it.
class D { public $self; function __construct(public string $name) { $this->self = $this; } function __destruct() { echo '~', $this->name, ' '; } }
function fill() { global $list; $list = [one(), 2]; }
function leak(string $name) { $d = new D($name); }
gc_collect_cycles();
fill();
leak('A');
leak('B');
$list = [];
leak('C');
gc_collect_cycles();
echo "\n";
fill();
$copy = $list;
leak('A');
$copy = null;
leak('B');
$list = 1;
leak('C');
leak('D');
gc_collect_cycles();
echo "\n";
