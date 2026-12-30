<?php
// Array literals whose elements are not all constant: `[$a, $b]`,
// `['k' => $a]`, `[$k => $a]`.
class D
{
    public function __construct(public string $n, public ?Closure $f = null) {}
    public function __destruct()
    {
        echo "~$this->n ";
        if ($this->f) {
            ($this->f)();
        }
    }
}
function id($v)
{
    return $v;
}
function j($a)
{
    echo json_encode($a), ' ', count($a), ' next ';
    try {
        $a[] = 'n';
        echo array_key_last($a), "\n";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}
$x = 'x';
$y = [1];
$s = 'key';

echo "-- lists\n";
j([$x]);
j([$x, $y]);
j([id($x), $x . 'y', 3, null, $y]);
j([$x, 1, 2, 3, 4, 5, 6, 7, $x]);
j([$x, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, $x]);
j([[$x], [[$x, $y]], []]);

echo "-- keys\n";
j(['a' => $x]);
j(['a' => $x, 'b' => $y, 'a' => 1]);
j([$s => $x, 'key' => $y]);
j([$x, 'a' => $x, $y]);
j(['a' => $x, $x]);
foreach (['12', '-5', '-0', '007', '9223372036854775807', '9223372036854775808', '-9223372036854775808', '', ' 1', '1 ', '1.5', '-'] as $k) {
    j([$k => $x]);
    j([$k . '' => $x, id($k) => 2, 'z' => $k]);
}
j(['12' => $x, '012' => $x, '-5' => $x]);
foreach ([7, -7, PHP_INT_MAX, true, false, null, 1.7, -1.7] as $k) {
    j([$k => $x]);
    j(['a' => 1, $k => $x, $k => 2]);
}
$long = str_repeat('long', 20);
$a = [$long => $x, 'b' => 1];
var_dump(isset($a[str_repeat('long', 20)]), $long);
$a[$long] = 2;
var_dump(count($a));

echo "-- replaced values\n";
$k = 'k';
$a = ['k' => new D('1'), 'k' => new D('2'), $k => new D('3')];
echo "made\n";
$a = null;
echo "\n";
$a = [$k => new D('4', function () { echo '(in 4) '; }), $k => 5];
j($a);

echo "-- references\n";
$r = 1;
$a = ['k' => &$r, 'k' => 2];
var_dump($r, $a);
$a = [$k => &$r, $k => 3, 'q' => &$r];
$a['q'] = 9;
var_dump($r, $a);
$v = &$x;
$a = [$v, $v, 'v' => $v];
$v = 'other';
j($a);
$kr = 'ref key';
$kk = &$kr;
j([$kk => $kk, 'ref key' => 1]);

echo "-- unpacking\n";
j([$x, ...[1, 2], $x]);
j(['a' => $x, ...['a' => 1, 'b' => 2], 'b' => $y]);
j([...$y, $x]);
j([$x, ...(function () { yield 'g' => 1; yield 2; })(), 'h' => 1]);

echo "-- undefined variables\n";
set_error_handler(function ($no, $msg) use (&$late) {
    echo "[$msg] ";
    $late = 'late';
    return true;
});
j([$u1]);
j([$u1, $late, $x]);
$late = null;
j(['a' => $u1, 'b' => $late]);
j([$u2 => $u3, '' => 1]);
restore_error_handler();
set_error_handler(function ($no, $msg) { throw new ErrorException($msg); });
foreach (['first', 'second', 'key'] as $w) {
    try {
        match ($w) {
            'first' => j([$u1, new D('never')]),
            'second' => j([new D('freed'), $u1]),
            'key' => j([$u2 => new D('value')]),
        };
    } catch (ErrorException $e) {
        echo $e->getMessage(), "\n";
    }
}
restore_error_handler();

echo "-- keys that are none\n";
foreach ([[], new D('obj'), STDIN] as $bad) {
    try {
        j([$bad => $x]);
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        j(['a' => $x, $bad => new D('dropped')]);
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
$bad = null;
try {
    var_dump([PHP_INT_MAX => $x, $y]);
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

echo "-- copies\n";
$a = ['a' => $x, 'b' => $y];
$b = $a;
$b['a'] = 'changed';
$b['c'] = 1;
j($a);
j($b);
for ($i = 0; $i < 3; $i++) {
    $rows[] = ['i' => $i, 'sq' => $i * $i, $i => $x];
}
j($rows);
[$p, [$q]] = [$x, [$y]];
['a' => $p, 'b' => $q] = ['a' => $q, 'b' => $p];
j([$p, $q]);
function g($x)
{
    $got = ['a' => $x, 'b' => yield $x, 'c' => [$x, yield 2]];
    j($got);
}
$g = g($x);
$g->current();
$g->send('sent');
$g->send('again');
$g = g(new D('in a generator'));
$g->current();
unset($g);
echo "\nend\n";
