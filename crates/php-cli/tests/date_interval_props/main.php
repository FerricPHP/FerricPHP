<?php
// What a DateInterval gives as its properties: to serialize(), __serialize(),
// var_dump(), var_export(), (array), json_encode(), foreach and a clone,
// from each way of making one, with a subclass and with added properties.
class Span extends DateInterval {
    public $label = 'none';
    protected $note = 1.5;
    public array $extra = [];
    public function __construct(string $spec = 'PT0S', array $extra = []) { parent::__construct($spec); $this->extra = $extra; }
}
#[AllowDynamicProperties]
class Loose extends DateInterval {}
function show(string $what, DateInterval $i): void {
    echo "== $what\n";
    echo serialize($i), "\n";
    echo json_encode($i->__serialize()), "\n";
    var_dump($i);
    var_export($i); echo "\n";
    echo json_encode((array) $i), "\n";
    echo json_encode($i), "\n";
    $keys = [];
    foreach ($i as $k => $v) { $keys[] = $k . '=' . var_export($v, true); }
    echo implode(' ', $keys), "\n";
    $back = unserialize(serialize($i));
    echo get_class($back), ' ', $back == $i ? 'equal' : 'differs', ' ', serialize($back) === serialize($i) ? 'same' : 'other', "\n";
    $c = clone $i;
    $c->d = 40; $c->invert = 1;
    echo serialize($c), "\n";
    echo $i->format('%y-%m-%d %h:%i:%s.%f %R %a'), "\n";
}
date_default_timezone_set('UTC');
show('iso', new DateInterval('P1Y2M3DT4H5M6S'));
show('weeks', new DateInterval('P2W'));
$a = new DateTimeImmutable('2020-01-31 10:00:00.250000');
$b = new DateTimeImmutable('2021-03-01 08:30:15.125000');
show('diff', $a->diff($b));
show('diff back', $b->diff($a));
show('string', DateInterval::createFromDateString('3 days ago + 2 hours'));
show('weekday', DateInterval::createFromDateString('last day of next month'));
$s = new Span('P3D', ['a' => 1]); $s->label = 'three';
show('subclass', $s);
$l = new Loose('PT90M'); $l->added = [1, 2]; $l->y = 7;
show('dynamic', $l);
// The class of a serialized interval swapped for a subclass's, as a
// library casting one to its own class does.
$plain = serialize($a->diff($b));
$as = unserialize(str_replace('O:12:"DateInterval"', 'O:4:"Span"', $plain));
show('cast', $as);
$i = new DateInterval('P1D');
$i->f = 0.5; $i->days = 3; $i->h = -2;
show('written', $i);
var_dump(get_object_vars($i), isset($i->days), isset($i->from_string), $i->from_string, property_exists($i, 'y'));
echo json_encode(unserialize('O:12:"DateInterval":3:{s:1:"y";i:2;s:1:"f";d:0.25;s:4:"days";b:0;}')->__serialize()), "\n";
// The table's entries in another order than the interval's own.
$j = new DateInterval('P2Y3M');
var_dump(get_object_vars($j));
unset($j->y);
$j->y = 5; $j->m = 6;
var_dump(get_object_vars($j), (array) $j);
echo serialize($j), "\n";
foreach ($j as $k => $v) { echo $k, '=', var_export($v, true), ' '; }
echo "\n";
$k = new Loose('P1D');
$k->days = 9; $k->zz = 1; $k->s = 30;
var_dump(get_object_vars($k));
echo serialize($k), "\n";
