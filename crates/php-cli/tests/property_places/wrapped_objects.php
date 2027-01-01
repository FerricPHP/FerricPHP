<?php error_reporting(E_ALL & ~E_DEPRECATED);
class P { public $n = null; public $z = 0; public $f = 'x'; protected $q = null; private $r = null; public ?int $u; public $ref; }
$p = new P; $p->dyn = null; $p->dz = 0; $x = null; $p->ref = &$x;
foreach ([0, ArrayObject::ARRAY_AS_PROPS] as $fl) foreach (['ArrayObject', 'ArrayIterator'] as $c) { $o = new $c($p, $fl); foreach (['n','z','f','q','r','u','ref','dyn','dz','none'] as $k) { if ($fl) echo json_encode([isset($o->$k), empty($o->$k), property_exists($o, $k)]); echo json_encode([isset($o[$k]), empty($o[$k]), $o->offsetExists($k), isset($o[$k][0])]), " $k\n"; } }
class S extends ArrayObject { public $own = null; public $ownz = 0; } $s = new S([], 0); $s = new ArrayObject(new S(['n' => null])); var_dump(isset($s['n']), isset($s['own']));
$o = new ArrayObject(['n' => null], 2); var_dump(isset($o->n), isset($o['n']), empty($o->n));
$t = new ArrayObject(new ArrayObject($p), 2); var_dump(isset($t->n), isset($t->z), empty($t->f));
class U extends ArrayObject { function offsetExists($k): bool { echo "E($k)"; return parent::offsetExists($k); } } $v = new U($p, 2); var_dump(isset($v->n), empty($v->n), empty($v->f));
