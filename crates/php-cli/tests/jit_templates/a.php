<?php
class D { function __construct(public $n) {} function __destruct() { echo "d{$this->n}\n"; } }
function f($s, $t, $i) {
    $x = 5;
    var_dump(['a' => $s, 'b' => $t, 'c' => $i, 'd' => $t, 'a' => $i]);
    var_dump(['k' => &$x, 'k' => 1, 'j' => 2], $x);
    var_dump(['k' => new D(1), 'k' => new D(2), '5' => 1, 5 => 2, '05' => 3, '' => 4, "-0" => 5, '-7' => 6]);
    echo "after\n";
    var_dump(['a' => [1], 'b' => ['x' => $s]] + ['z' => $t]);
    $big = ['k1'=>1,'k2'=>2,'k3'=>3,'k4'=>4,'k5'=>5,'k6'=>6,'k7'=>7,'k8'=>8,'k9'=>$i,'k10'=>10,'k11'=>11,'k12'=>12,'k13'=>13,'k14'=>14,'k15'=>15,'k16'=>16,'k17'=>$s];
    var_dump(count($big), $big['k17'], array_key_last($big));
    var_dump([$s => 1, 'lit' => $undefined, $i => 2, 1.5 => 3, true => 4, null => 5]);
}
f("str", str_repeat("y", 3), 42);
// Unpacking into a literal: lists, integer and string keys, references,
// the last index taken, generators, what cannot be unpacked.
function sp($list, $i) {
    $h = ['a' => 1, 5 => 2, 'b' => 3, '7' => 4];
    $x = 1; $refs = [&$x, 2]; $y = 3; $solo = [&$y]; unset($y);
    var_dump([...$list, $i], [0, ...$list, ...$list], [...$h, ...$list, 'a' => 9], [...[], ...[1]], [...$refs, ...$solo]);
    $x = 5; var_dump($refs[0]);
    $full = [PHP_INT_MAX => 1];
    try { var_dump([...$full, ...$list]); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { var_dump([PHP_INT_MAX => 0, ...$list]); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    var_dump([...(function () { yield 1; yield 'k' => 2; yield 3; })(), ...new ArrayIterator(['z' => 1, 2])]);
    $five = 5; try { var_dump([...$five]); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { var_dump([...new stdClass]); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    $holes = [1, 2, 3, 4]; unset($holes[1]);
    var_dump([...$holes, ...[new D(7), new D(8)]]);
    echo "sp end\n";
}
sp([1, "two", [3]], 4);
sp([], null);
