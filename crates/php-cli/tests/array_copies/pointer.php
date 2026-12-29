<?php
// The internal pointer where an array is separated, squeezed or handed on:
// it is past the end in most cases, since only that shows which of two arrays
// was copied.
class Holder
{
    public $list;
    public static $shared;
    public function __get($name)
    {
        return null;
    }
}
function past(array $a): array
{
    end($a);
    next($a);
    return $a;
}
function at(array $a): string
{
    return var_export(key($a), true);
}
// The array and the one that shared it, after both got one more element (by
// reference, so that nothing is copied for it).
function both(string $what, array &$kept, array &$other): void
{
    $kept['more'] = 1;
    $other['more'] = 1;
    echo $what, ': ', at($kept), ' ', at($other), "\n";
}
function drop(array &$a, $key): void
{
    unset($a[$key]);
}

// unset() of what isn't there separates the array, and the pointer of the copy
// goes to the first element; the other array keeps its own.
foreach (['list' => [1, 2, 3], 'hash' => ['a' => 1, 'b' => 2, 'c' => 3]] as $form => $a) {
    $kept = past($a);
    $no = 'no';
    $far = 77;
    $c = $kept;
    unset($c['no']);
    both("$form, a name", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c[77]);
    both("$form, a number", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c[$no], $c[$far]);
    both("$form, variables", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c[null]);
    both("$form, null", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c['no'][1]);
    both("$form, below what isn't there", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c[$no]['x']['y']);
    both("$form, two below", $kept, $c);
    $kept = past($a);
    $c = $kept;
    unset($c['no']->x);
    both("$form, a property of what isn't there", $kept, $c);
    $kept = past($a);
    $c = ['in' => $kept];
    unset($c['in']['no']);
    both("$form, an element's", $kept, $c['in']);
    $kept = past($a);
    $c = [[$kept]];
    unset($c[0][0][$no]);
    both("$form, an element's element's", $kept, $c[0][0]);
    $kept = past($a);
    $o = new Holder;
    $o->list = $kept;
    unset($o->list['no']);
    both("$form, a property's", $kept, $o->list);
    $kept = past($a);
    $o->list = [5 => $kept];
    unset($o->list[5][$far]);
    both("$form, a property's element's", $kept, $o->list[5]);
    $kept = past($a);
    Holder::$shared = $kept;
    unset(Holder::$shared['no']);
    both("$form, a static property's", $kept, Holder::$shared);
    $kept = past($a);
    $GLOBALS['g'] = $kept;
    unset($GLOBALS['g']['no']);
    both("$form, a global's", $kept, $GLOBALS['g']);
    $kept = past($a);
    $name = 'c';
    $c = $kept;
    unset($$name['no']);
    both("$form, a variable variable's", $kept, $c);
    $kept = past($a);
    $c = $kept;
    drop($c, 'no');
    both("$form, a parameter by reference", $kept, $c);
    $kept = past($a);
    $c = $kept;
    $r = &$c;
    unset($r[$far]);
    both("$form, a reference", $kept, $c);
    unset($r);
    $kept = past($a);
    $c = $kept;
    foreach ([[], new Holder] as $wrong) {
        try {
            unset($c[$wrong]);
        } catch (TypeError $e) {
            echo $e->getMessage(), "\n";
        }
    }
    both("$form, no key at all", $kept, $c);
    $kept = past($a);
    $c = $kept;
    try {
        $c[[]] = 1;
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    both("$form, written to no key at all", $kept, $c);
    // Nobody else holds it: nothing is copied.
    $c = past($a);
    unset($c['no']);
    both("$form, held alone", $c, $c);
    // The pointer on an element: nothing to see.
    $kept = $a;
    next($kept);
    $c = $kept;
    unset($c['no']);
    both("$form, on an element", $kept, $c);
    // An object that takes the key itself.
    $o = new ArrayObject(past($a));
    unset($o['no']);
    $c = $o->getArrayCopy();
    both("$form, an object's", $c, $c);
}

// A full array with holes is squeezed for the next element. A pointer past
// the end stays where it is, and stands on an element again when there are
// enough of them.
for ($n = 6; $n <= 9; $n++) {
    for ($holes = 1; $holes <= 4; $holes++) {
        $a = [];
        for ($i = 0; $i < $n; $i++) {
            $a["k$i"] = $i;
        }
        for ($i = 0; $i < $holes; $i++) {
            unset($a['k' . $i * 2]);
        }
        $a = past($a);
        echo "$n without $holes:";
        for ($i = 0; $i < 12; $i++) {
            $a["n$i"] = $i;
            echo ' ', key($a) ?? '-';
        }
        prev($a);
        echo ', back to ', key($a) ?? '-', "\n";
    }
}
// Emptied and filled again.
$a = past(['a' => 1, 'b' => 2, 'c' => 3, 'd' => 4, 'e' => 5, 'f' => 6, 'g' => 7, 'h' => 8]);
foreach (array_keys($a) as $k) {
    if ($k !== 'h') {
        unset($a[$k]);
    }
}
for ($i = 0; $i < 9; $i++) {
    $a["n$i"] = $i;
    echo key($a) ?? '-', ' ';
}
echo "\n";
// foreach by reference over an array that is squeezed meanwhile.
$a = ['a' => 1, 'b' => 2, 'c' => 3, 'd' => 4, 'e' => 5, 'f' => 6, 'g' => 7, 'h' => 8];
unset($a['a'], $a['c']);
$a = past($a);
foreach ($a as $k => &$v) {
    echo $k, ' ';
    if (count($a) < 12) {
        $a["$k+"] = 1;
        echo '(', key($a) ?? '-', ') ';
    }
}
unset($v);
echo "\n";

// The holes of a hash: a copy has none, and array_rand() counts them.
$h = [];
for ($i = 0; $i < 20; $i++) {
    $h["k$i"] = $i;
}
for ($i = 0; $i < 9; $i++) {
    unset($h['k' . $i * 2]);
}
$c = $h;
unset($c['no']);
foreach (['kept' => $h, 'separated' => $c] as $name => $a) {
    mt_srand(3);
    echo $name;
    for ($i = 0; $i < 9; $i++) {
        echo ' ', array_rand($a);
    }
    echo "\n";
}
