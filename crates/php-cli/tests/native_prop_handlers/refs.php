<?php
class Span extends DateInterval { public $t = 1; }
foreach ([new DateInterval('P1Y2D'), new Span('P1Y2D')] as $i) {
    echo get_class($i), "\n";
    $r = &$i->y; $r = 5; unset($r); var_dump($i->y);
    $i->d .= '1'; var_dump($i->d);
    try { $i->y[] = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    try { $i->y->z = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    foreach ([1] as $i->m) {} var_dump($i->m);
    $f = function (&$x) { $x = 9; }; $f($i->s); var_dump($i->s);
    $i->h++; --$i->i; var_dump($i->h, $i->i);
    unset($i->y); var_dump($i->y, isset($i->y));
    var_dump(array_key_exists('y', (array) $i), count(get_object_vars($i)));
}
// Assigning by reference, a reference in an array, a reference to "days" and to a name that is not the interval's.
foreach ([new DateInterval('P1Y2D'), new Span('P1Y2D')] as $i) {
    $x = 7;
    try { $i->y = &$x; $x = 8; var_dump($i->y); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    $a = [&$i->d]; $a[0] = 50; var_dump($i->d);
    $g = function () use (&$i) { static $n = 0; return $n++; };
    $r = &$i->days; var_dump($r); unset($r);
    var_dump(count(get_object_vars($i)));
    $r = &$i->nope; var_dump($r); unset($r);
}
