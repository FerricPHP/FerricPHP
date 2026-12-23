<?php
class One { public $a = 'one-a'; public $n = 1; private $name = 'One'; protected $prot = 'p1'; function who() { return $this->name; } }
class Two { private $name = 'Two'; public $x = 0; public $n = 2; public $a = 'two-a'; function who() { return strtolower($this->name) . static::class; } function __get($k) { return "magic $k"; } }
class Other extends One { protected $prot = 'other'; }
class P1 { public $label = 'l1'; function name() { return 'P1'; } }
class P2 { public $pad = 0; public $label = 'l2'; function name() { return 'P2'; } }
enum Suit: string { case H = 'h'; const label = 1; function name() { return $this->name . $this->value; } function __get2() {} }
class Owner { private $secret = 's3cret'; function render() { ob_start(); include __DIR__ . '/tpl.php'; return ob_get_clean(); } }
class Guest { private $secret = 'guest'; function render($o) { $that = $o; ob_start(); try { include __DIR__ . '/tpl.php'; } finally { $r = ob_get_clean(); } return $r; } }
class Vault { public $first = 1; private $secret = 'vault'; }
class Mag { private $d = []; function __get($k) { return $this->d[$k] ?? "no $k"; } function __set($k, $v) { $this->d[$k] = $v; } function __isset($k) { return isset($this->d[$k]); } function __call($n, $a) { return $n . count($a) . $this->own(); } private function own() { return 'own'; } }
trait Tr { public $n = 0; private $t = 'tr'; public string $hook { get => $this->t . self::class . $this->n; } function bump() { $this->n++; $this->t .= static::class; return $this; } }
class T1 { use Tr; } class T2 { public $pad1; public $pad2; use Tr; }
class Mine extends ArrayObject { function count(): int { return 10 + parent::count(); } }
class Typed { public int $i = 1; public readonly int $r; function __construct() { $this->r = 1; } }
class Stat { private static $n = 0; private $v = 7; static function next() { return ++self::$n; } function own() { return $this->v . $this->next(); } }
