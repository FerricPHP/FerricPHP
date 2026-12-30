<?php
// `.`: when each operand is read and converted.
class T
{
    public function __construct(public string $s, public ?Closure $f = null) {}
    public function __toString(): string
    {
        echo "<$this->s>";
        if ($this->f) {
            ($this->f)();
        }
        return $this->s;
    }
    public function __destruct()
    {
        echo "~$this->s ";
    }
}

function id($v)
{
    return $v;
}

echo "-- order of conversions\n";
$b = 'before';
$o = new T('o', function () use (&$b) { $b = 'changed'; });
var_dump('a' . $b . $o . $b . '.');
$b = 'before';
var_dump($b . '-' . $b . $o . $b);
$b = 'before';
var_dump($o . $b . $o . '.' . new T('new') . $b);
$n = 5;
$p = new T('p', function () use (&$n) { $n = 1.5; });
var_dump($n . '/' . $n . $p . $n . '/' . $n);

echo "-- a conversion that throws\n";
function thrower($x)
{
    $t = new T('t', function () { throw new Exception('no string'); });
    try {
        return $x . '1' . $x . '2' .
            $t .
            new T('never') . $x;
    } catch (Exception $e) {
        return get_class($e) . '@' . $e->getLine() . ':' . $e->getMessage();
    }
}
var_dump(thrower('x'));
var_dump(thrower(new T('arg')));

echo "-- undefined variables\n";
set_error_handler(function ($no, $msg, $file, $line) use (&$y) {
    echo "[$msg @$line]";
    $y = 'set';
    return true;
});
$x = 'x';
var_dump($x . '1' . $x . $undef . $x . '2' . $x);
$y = 'y';
var_dump($x . '1' . $y .
    $undef .
    $y . '2' . $x);
var_dump($undef . '1' . $y . $undef);
$y = 'y';
var_dump($x . '-' . $y . [] . $y . '-' . $x);
restore_error_handler();

echo "-- a handler that throws\n";
set_error_handler(function ($no, $msg) {
    throw new ErrorException($msg);
});
function in_the_middle($a)
{
    try {
        return $a . 'one' . $a . $missing . $a . 'two';
    } catch (ErrorException $e) {
        return $e->getMessage() . '@' . $e->getLine();
    }
}
var_dump(in_the_middle(str_repeat('m', 20)));
var_dump(in_the_middle(new T('tmp')));
restore_error_handler();

echo "-- references, null, bool, numbers\n";
$v = 'v';
$r = &$v;
$i = 7;
$j = &$i;
$z = null;
$k = &$z;
var_dump($r . '-' . $v . '-' . $r);
var_dump($j . '-' . $i . '-' . $j . $k . $z . '.');
var_dump($r . true . $r . false . $r . 1.0 . $r . 0.1 . $r . -0.0 . 1e100);
var_dump(PHP_INT_MIN . $v . PHP_INT_MAX . $v . -1 . $v . 0);
$min = PHP_INT_MIN;
$max = PHP_INT_MAX;
$neg = -10;
var_dump($min . ',' . $max . ',' . $neg . ',' . $i);
