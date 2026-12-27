<?php
// Writes inside a property of an object nothing else holds: the property's
// value outlives the object for the rest of the statement.
class Declared
{
    public $list;
    public array $typed;
    function __construct($n) { $this->list = $this->typed = range(1, $n); }
}
#[AllowDynamicProperties]
class Dynamic
{
    function __construct($n) { $this->list = $this->typed = range(1, $n); }
}
class Told extends Declared
{
    function __destruct() { echo count($this->list), ' ', end($this->list), "\n"; }
}
function make($class, $n) { return new $class($n); }

$bad = 0;
foreach (['Declared', 'Dynamic'] as $class) {
    for ($n = 1; $n <= 70; $n++) {
        make($class, $n)->list[] = 'one more';
        make($class, $n)->list['key'] = 'a key';
        make($class, $n)->typed[] = 'one more';
        make($class, $n)->list[0]++;
        make($class, $n)->list[$n] ??= 'new';
        make($class, $n)->list['a']['b'][] = $n;
        unset(make($class, $n)->list[0]);
        $r = &make($class, $n)->list;
        $r[] = 'by reference';
        $made = [range(100, 100 + $n), range(200, 200 + $n), range(300, 300 + $n), range(400, 400 + $n)];
        foreach ($made as $i => $a) {
            if ($a !== range(100 + 100 * $i, 100 + 100 * $i + $n)) $bad++;
        }
        if (count($r) !== $n + 1 || $r[$n] !== 'by reference') $bad++;
    }
}
echo "wrong: $bad\n";
make('Told', 3)->list[] = 'not in the object';
$kept = make('Told', 3);
(fn() => $kept)()->list[] = 'in the object';
echo count($kept->list), "\n";
unset($kept);
echo "end\n";
