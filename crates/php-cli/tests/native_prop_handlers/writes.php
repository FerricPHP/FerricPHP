<?php
// Writes of the interval's own names: converted as `zval_get_long()` and
// `zval_get_double()` convert, written to the interval, the assigned value
// the expression's; every site runs several times.
class Span extends DateInterval {
    public $t = 0;
    function set($n, $v) { return $this->$n = $v; }
    function setd($v) { $this->d = $v; return $this->d; }
    function all() { return [$this->y, $this->m, $this->d, $this->h, $this->i, $this->s, $this->f, $this->invert, $this->days]; }
}
class Late extends DateInterval { function __construct() {} }
function show(string $what, callable $f) {
    $out = [];
    for ($k = 0; $k < 3; $k++) {
        try { $out[] = json_encode($f($k)); } catch (Throwable $e) { $out[] = get_class($e) . ': ' . $e->getMessage(); }
    }
    echo $what, ': ', implode(' | ', $out), "\n";
}
foreach (['DateInterval', 'Span'] as $class) {
    echo "$class\n";
    $i = new $class('P1Y2M3DT4H5M6S');
    show('int', function ($k) use ($i) { $r = ($i->d = $k + 1); return [$r, $i->d]; });
    show('each', function ($k) use ($i) { $i->y = $k; $i->m = $k + 1; $i->h = $k + 2; $i->i = $k + 3; $i->s = $k + 4; $i->invert = $k % 2; return [$i->y, $i->m, $i->h, $i->i, $i->s, $i->invert, $i->format('%y %m %h %i %s %R')]; });
    show('numeric string', function ($k) use ($i) { $r = ($i->d = "1$k"); return [$r, $i->d]; });
    show('float', function ($k) use ($i) { $r = ($i->h = $k + 0.9); return [$r, $i->h]; });
    show('bool and null', function ($k) use ($i) { $i->m = true; $i->s = null; return [$i->m, $i->s]; });
    show('text', function ($k) use ($i) { $r = @($i->d = "x$k"); return [$r, $i->d]; });
    show('array', function ($k) use ($i) { $r = @($i->d = [$k]); return [$r, $i->d]; });
    show('object', function ($k) use ($i) { $r = @($i->d = new stdClass); return [$r, $i->d]; });
    show('f', function ($k) use ($i) { $r = ($i->f = $k / 8); return [$r, $i->f, $i->format('%f %F')]; });
    show('f, text', function ($k) use ($i) { $i->f = "0.$k"; return $i->f; });
    show('f, large', function ($k) use ($i) { $i->f = 1e300; return $i->f; });
    show('invert, large', function ($k) use ($i) { $i->invert = 4294967297 + $k; return $i->invert; });
    show('compound', function ($k) use ($i) { $i->d += 2; $i->s -= 1; $i->y *= 2; $i->f += 0.5; return [$i->d, $i->s, $i->y, $i->f]; });
    show('incdec', function ($k) use ($i) { $a = $i->d++; $b = ++$i->h; $c = $i->i--; return [$a, $b, $c, $i->d, $i->h, $i->i]; });
    show('days', function ($k) use ($i) { $r = @($i->days = $k); return [$r, $i->days]; });
    show('variable name', function ($k) use ($i) { $n = ['d', 'h', 'f'][$k]; $i->$n = 7; return $i->$n; });
    if ($i instanceof Span) {
        show('inside', fn ($k) => [$i->set('d', $k), $i->setd($k + 5), $i->set('t', $k), $i->t]);
        echo json_encode($i->all()), "\n";
    }
    // A warning's handler that lets go of the object while its field is written.
    $j = new $class('P1D');
    set_error_handler(function ($no, $msg) use (&$j) { echo "handler: $msg\n"; $j = null; return true; });
    try { $j->d = new stdClass; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    var_dump($j);
    restore_error_handler();
    $d = (new DateTime('2020-01-01'))->diff(new DateTime('2021-03-05 10:00'));
    show('a diff', function ($k) use ($d) { $d->d = $k; return [$d->days, $d->d, $d->format('%a %d')]; });
}
$l = new Late;
show('not constructed', function ($k) use ($l) { $r = @($l->d = $k); return [$r, @$l->d, (array) $l]; });
