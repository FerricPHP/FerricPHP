<?php
// How many possible roots (gc_status()['roots']) one statement makes, of a
// value that a variable, a reference, an element or a property holds.
class N { public $p; public array $t = []; public static $s; }
function one($x) { return 1; }
function byRef(&$x) { return 1; }
$statements = [
    'count(@)', 'sizeof(@)', '@ == 1', '@ != null', '@ < 5', '@ <=> @', '@ xor true', 'switch (@) { case 1: break; default: }',
    '$x = (array)@', '$x = clone (object)@', '$x = [...@]', '$x = isset(@)', '$x = empty(@)', '$x = @ ?? 1', '$x = is_array(@)', 'one(@)', 'byRef(@)',
    'reset(@)', 'end(@)', 'next(@)', '$x = reset(@)', '$x = next(@)', 'current(@)', 'array_pop(@)', 'array_push(@, 1)', 'array_shift(@)', 'array_unshift(@, 1)', 'array_splice(@, 0, 0)', '$x = array_splice(@, 0, 1)',
    'array_walk(@, fn(&$x) => 1)', 'preg_match("/a/", "a", @)', 'preg_replace("/a/", "b", "a", 1, @)', 'settype(@, "array")', '$z = [3, 1]; settype($z, "array")',
    'sort(@)', 'rsort(@)', 'asort(@)', 'arsort(@)', 'natsort(@)', 'natcasesort(@)', 'usort(@, fn($a, $b) => 0)', 'uasort(@, fn($a, $b) => 0)', 'uksort(@, fn($a, $b) => 0)',
    '@ += [5 => 1]', '@[0] = [1]', '@[0] = 1', '@[] = 1', '@[0][] = 1', '@ = [1]', '$x = array_replace(@, [1])', '$x = array_replace_recursive(@, [1])', '$x = array_merge(@, [1])', '$x = array_merge(["a" => @], ["a" => 1])',
    'foreach (@ as $x) {}', 'foreach (@ as $k => $x) {}', 'foreach (@ as &$x) {}', 'foreach (@ as $rr) {}',
];
$array = '[[$n], [$n, 4]]';
$object = 'new N; @->p = [$n]; @->t = [[$n], [$n]]; @->s1 = [$n]';
$values = [
    'array' => ['$v', '$v = ' . $array],
    'reference to an array' => ['$v', '$v = ' . $array . '; $rr = &$v'],
    'shared array' => ['$v', '$v = ' . $array . '; $w = $v'],
    'array of a reference' => ['$v', '$v = ' . $array . '; $rr = &$v[0]'],
    'element' => ['$h[0]', '$h = [' . $array . ', 1]'],
    'reference to an element' => ['$h[0]', '$h = [' . $array . ', 1]; $rr = &$h[0]'],
    'property' => ['$h->p', '$h = new N; $h->p = ' . $array],
    'property with a type' => ['$h->t', '$h = new N; $h->t = ' . $array],
    'reference to a property' => ['$h->p', '$h = new N; $h->p = ' . $array . '; $rr = &$h->p'],
    'reference to a property with a type' => ['$h->t', '$h = new N; $h->t = ' . $array . '; $rr = &$h->t'],
    'static property' => ['N::$s', 'N::$s = ' . $array],
    'list of numbers' => ['$v', '$v = [$n, 1, 2]'],
    'hash of strings' => ['$v', '$v = ["b" => "b$n", "a" => "a$n"]'],
    'object' => ['$v', '$v = ' . str_replace('@', '$v', $object)],
    'reference to an object' => ['$v', '$v = ' . str_replace('@', '$v', $object) . '; $rr = &$v'],
];
$roots = [];
foreach ($values as $name => [$value, $setup]) {
    echo "$name\n";
    foreach ($statements as $i => $statement) {
        $code = str_replace('@', $value, $statement);
        $measure = eval('return function () { $n = 3; $rr = $x = null; ' . $setup . '; gc_collect_cycles(); $before = gc_status()["roots"];
            try { ' . $code . '; } catch (Error) { return "-"; } return gc_status()["roots"] - $before; };');
        $line[] = "$statement: " . @$measure();
        if (count($line) == 6 || $i == count($statements) - 1) {
            echo '  ', implode(' | ', $line), "\n";
            $line = [];
        }
    }
}
// compact() takes the values of the variables, not their references.
(function () {
    $n = 3; $v = [[$n]]; $rr = &$v; gc_collect_cycles(); $before = gc_status()['roots'];
    $x = compact('v'); echo 'compact: ', gc_status()['roots'] - $before;
    $x = compact(['v']); echo ' ', gc_status()['roots'] - $before, "\n";
})();
// (Of these PHP 8.5 makes none, or fewer: there they don't hold what they sort.)
(function () {
    $twoArrays = function (&$v) { $z = array_keys($v); array_multisort($z, $v); };
    foreach (['ksort' => 'ksort', 'krsort' => 'krsort', 'array_multisort' => 'array_multisort', 'of two' => $twoArrays] as $name => $sort) {
        foreach ([[3, 1, 2], ['b' => 1, 'a' => 2], [[rand()], [rand()]], [4], []] as $v) {
            $v[] = count($v); gc_collect_cycles(); $before = gc_status()['roots'];
            $sort($v); echo $name, ': ', gc_status()['roots'] - $before, "\n";
        }
    }
})();
