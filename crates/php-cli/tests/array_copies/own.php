<?php
// Which arrays are one of their own and which are still the one they were
// made from: debug_zval_dump() tells by the count, and "interned" for the one
// empty array all share.
class H
{
    public $p = [];
    public array $t = [];
    public ?iterable $i = [];
    public static $s = [];
    public static array $u = [];
    private array $q = [];
    public function add($x)
    {
        $this->q += $x;
        return $this->q;
    }
}
function show(string $what, ...$x): void
{
    ob_start();
    debug_zval_dump(...$x);
    $dump = ob_get_clean();
    echo $what, ': ', trim(preg_replace('/\s+/', ' ', $dump)), "\n";
}

// += of a property or a reference with a type makes a new array, also when the
// array is added to itself, as two empty ones are; any other += writes to the
// array that is there.
$e = [];
$l = [1, 2];
foreach (['empty' => $e, 'list' => $l] as $name => $a) {
    $o = new H;
    $o->p = $o->t = $o->i = H::$s = H::$u = $a;
    $o->p += $a;
    show("$name, property", $o->p);
    $o->t += $a;
    show("$name, typed property", $o->t);
    $o->i += $a;
    show("$name, iterable property", $o->i);
    H::$s += $a;
    show("$name, static property", H::$s);
    H::$u += $a;
    show("$name, typed static property", H::$u);
    $o->t = $a;
    $n = 't';
    $o->$n += $a;
    show("$name, by name", $o->t);
    $o->t = $a;
    $o->t += $o->t;
    show("$name, itself", $o->t);
    $o->t = $a;
    $o->t += [];
    show("$name, nothing to add", $o->t);
    $o->t = $a;
    $x = $o->t += $a;
    show("$name, as a result", $x);
    $o->t = $a;
    $r = &$o->t;
    $r += $a;
    show("$name, typed reference", $r);
    unset($r);
    $r = &$o->i;
    $o->i += $a;
    show("$name, property that is one", $o->i);
    unset($r);
    $d = new stdClass;
    $d->p = $a;
    $d->p += $a;
    show("$name, dynamic property", $d->p);
    $k = [$a];
    $k[0] += $a;
    show("$name, element", $k[0]);
    $k = $a;
    $k += $a;
    show("$name, variable", $k);
    show("$name, sum", $a + $a);
}
show('private', (new H)->add($e));

// What only shows where the array was copied: a reference nobody else holds is
// its value then, and what the old array held is a possible root.
function lone($v): array
{
    $a = [1, $v];
    $r = &$a[1];
    return $a;
}
function past(array &$a): void
{
    end($a);
    next($a);
}
$o = new H;
$o->t = lone(2);
$o->t += [9 => 1];
show('typed, a reference in it', $o->t);
$o->p = lone(2);
$o->p += [9 => 1];
show('a reference in it', $o->p);
H::$u = lone(2);
H::$u += [9 => 1];
show('typed static, a reference in it', H::$u);
$o->p = $o->t = [1];
array_pop($o->t);
array_pop($o->p);
$o->t += [];
$o->p += [];
show('emptied', $o->t, $o->p);
foreach (['number' => rand(1, 1), 'string' => 'a' . rand(1, 1), 'array' => [rand(1, 1)], 'object' => new H] as $name => $in) {
    $o->t = [$in];
    $o->p = [$in];
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $o->t += [1 => 1];
    $typed = gc_status()['roots'];
    $o->p += [1 => 1];
    echo "$name in it: ", $typed - $before, ' and ', gc_status()['roots'] - $typed, " possible roots\n";
}
foreach (['p', 't'] as $n) {
    $o->$n = [1, 2];
    past($o->$n);
    $o->$n += [5 => 1];
    echo "$n by name, past the end: ", var_export(key($o->$n), true), "\n";
}

// An emptied list or hash unpacked adds nothing, so the result is no list yet.
$g = [1];
unset($g[0]);
$h = ['a' => 1];
unset($h['a']);
foreach (['empty' => $e, 'emptied list' => $g, 'emptied hash' => $h] as $name => $a) {
    show("unpacked, $name", [...$a], [...$e, ...$a], [...$a, 1], [1, ...$a]);
    show("unpacked, $name and keys", ['a' => 1, ...$a], [...$a, 'a' => 1]);
}
