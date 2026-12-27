<?php
// Tables whose keys share one hash chain, and ordinary ones, go through the
// same compiled code, request by request (`v`): 1 colliding, 2 ordinary,
// 3 colliding, but too few to matter.
require_once __DIR__ . '/names.php';
require_once __DIR__ . '/sites.php';

$v = (int) $_GET['v'];
$names = array_keys(MAP);
$ints = array_keys(INTS);
if ($v == 2) {
    for ($i = 3; $i < 300; $i++) {
        $names[$i] = "name$i";
        $ints[$i] = $i == 5 ? 5 << 32 : $i * 7 + 1;
    }
} elseif ($v == 3) {
    $names = array_slice($names, 0, 40);
    $ints = array_slice($ints, 0, 40);
}

function show(string $what, mixed ...$values): void
{
    echo $what, ':';
    foreach ($values as $x) {
        echo ' ', is_array($x) ? count($x) . '/' . substr(md5(serialize($x)), 0, 12) : var_export($x, true);
    }
    echo "\n";
}

for ($round = 1; $round <= 2; $round++) {
    echo "-- round $round\n";
    show('dims', ...dims($names, $ints));
    show('in place', ...in_place($names, $ints));
    show('to empty', ...to_empty($names, $ints));
    show('literals', ...literals($names, $ints));
    show('builtins', ...builtins($names, $ints));
    show('callbacks', ...callbacks($names, $ints));
    show('sorts', ...sorts($names, $ints));
    show('walks', ...walks($names, $ints));
    show('named', ...named_arguments($names));
    show('objects', ...objects($names));
    show('statics', ...statics($names, $ints));
    show('symbols', ...symbols($names));
    show('texts', ...texts($names, $ints));
    show('cycles', ...cycles($names, $ints));
}

// A class and a function whose members and variables have these names.
$some = array_slice($names, 0, 150);
$body = $vars = '';
foreach ($some as $i => $n) {
    $body .= "const $n = $i; static \$s$n = $i; public \$$n = $i; function $n() { return self::$n + self::\$s$n + \$this->$n; }\n";
    $vars .= "\$$n = $i; ";
}
eval("class Members { $body }
    function many_variables(\$how) { $vars return include __DIR__ . '/inner.php'; }
    function in_names(\$x) { return in_array(\$x, " . var_export($names, true) . ', true); }
    function in_ints($x) { return in_array($x, ' . var_export($ints, true) . ', true); }');
$o = new Members();
$sum = 0;
foreach ($some as $n) {
    Members::${"s$n"}++;
    $o->$n += 2;
    $sum += $o->$n() + constant("Members::$n");
}
show('members', $sum, get_object_vars($o), get_class_vars('Members'), (new ReflectionClass('Members'))->getConstants());
show('variables', many_variables(1), many_variables(2), many_variables(1));
$hits = 0;
foreach ($names as $n) {
    $hits += in_names($n) + in_names($n . 'x') + in_names('@') * 1000;
}
foreach ($ints as $k) {
    $hits += in_ints($k) + in_ints($k + 2) * 1000 + in_ints((string) $k) * 1000;
}
show('in_array', $hits);

// What the request leaves behind.
foreach ($names as $i => $n) {
    $GLOBALS[$n] = [$n => [$n => $i], 'o' => new ArrayObject([$n => $i])];
    $left[$n] = "$n$i";
    $left[$ints[$i]] = [$left[$n]];
}
$left['self'] = &$left;
$object = (object) array_fill_keys($names, $left);
show('left', count($GLOBALS) > count($names), count($left));
