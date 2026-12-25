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
