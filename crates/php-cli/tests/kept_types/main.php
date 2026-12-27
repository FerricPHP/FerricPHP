<?php
$v = (int) $_GET['v'];
require __DIR__ . '/sites.php';
function said($f) {
    try { return $f(); } catch (Error $e) { return get_class($e) . ': ' . $e->getMessage() . ' @' . basename($e->getFile()) . ':' . $e->getLine(); }
}
// A is a T by an alias, by nothing, by a parent, by an interface.
if ($v === 1) { require __DIR__ . '/a.php'; class_alias('A', 'T'); }
elseif ($v === 2) { require __DIR__ . '/a.php'; }
elseif ($v === 3) { class T implements Countable { function count(): int { return 1; } } require __DIR__ . '/of_t.php'; class B extends A {} }
elseif ($v === 4) { require __DIR__ . '/a.php'; interface T {} class B extends A implements T, Countable { function count(): int { return 2; } } }
elseif ($v === 5) { require __DIR__ . '/a.php'; class_alias('ArrayObject', 'T'); }
$a = new A;
$objects = ['A' => $a];
if (class_exists('B', false)) { $objects['B'] = new B; }
$objects['AO'] = new ArrayObject([1]);
$objects['A2'] = new A;
$u1 = new U1; $u2 = new U2;
foreach ($objects as $k => $o) {
    echo "$k:\n";
    foreach (['one', 'maybe', 'either', 'text', 'both', 'all', 'Lib\own', 'Lib\other'] as $f) {
        echo " $f: ", said(fn () => $f($o)), "\n";
    }
    echo ' all: ', said(fn () => all($a, $o, $a)), ' ', said(fn () => all($o, 1)), ' ', said(fn () => all(x: $o)), "\n";
    echo ' some: ', said(fn () => some('n', $o, null, $o)), "\n";
    echo ' byref: ', said(function () use ($o) { return byref($o) . gettype($o); }), "\n";
    echo ' method: ', said(fn () => (new Site)->m($o)), ' ', said(fn () => (new SubSite)->m($o)), "\n";
    echo ' self: ', said(fn () => Site::s(new Site, $o)), ' ', said(fn () => SubSite::s(new SubSite, $o)), ' ', said(fn () => SubSite::s($o, $o)), "\n";
    echo ' invoke: ', said(fn () => (new Site)($o)), ' ', said(fn () => implode(',', array_map('one', [$o, $o]))), "\n";
    echo ' trait: ', said(fn () => $u1->t($u1, $o)), ' ', said(fn () => $u2->t($u2, $o)), ' ', said(fn () => $u2->t($u1, $o)), "\n";
    echo ' closure: ', said(fn () => (function (T $x) { return get_class($x); })($o)), ' ', said(fn () => (fn (T $x) => get_class($x))($o)), "\n";
    echo ' known: ', said(fn () => known($o, fn () => 1, [])), "\n";
}
echo said(fn () => either('7')), ' ', said(fn () => either('x')), ' ', said(fn () => text(7)), ' ', said(fn () => maybe(null)), ' ', said(fn () => one(null)), ' ', said(fn () => preset()), "\n";
if ($v === 2) {
    class_alias('A', 'T');
    echo 'now: ', said(fn () => one($a)), ' ', said(fn () => all($a, $a)), ' ', said(fn () => maybe($a)), "\n";
}
