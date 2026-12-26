<?php
class Stable { public $a = 'sa'; public $b = 'sb'; public $c = 5; function m() { return 'sm'; } function p() { return $this->q(); } protected function q() { return 'sq'; } }
#[AllowDynamicProperties]
class Dyn {
    function __construct($v) { foreach ($v === 1 ? ['a', 'b', 'c'] : ($v === 2 ? ['c', 'x', 'b', 'a'] : ['b']) as $k) { $this->$k = "d$k"; } if (isset($this->c)) { $this->c = 7; } }
}
abstract class Top {
    private $own = 'top';
    protected $shared = 'shared';
    private function hidden() { return 'top hidden'; }
    protected function step() { return 'top step'; }
    function run() { return $this->own . '|' . $this->hidden() . '|' . $this->step() . '|' . $this->shared; }
    function other(Top $o) { return $o->own . '|' . $o->hidden() . '|' . $o->step(); }
}
class Left extends Top { public $own = 'left'; public function hidden() { return 'left hidden'; } protected function step() { return 'left step'; } function sib($o) { return $o->step() . $o->shared; } }
class Right extends Top { protected $shared = 'right shared'; private function hidden() { return 'right hidden'; } protected function step() { return parent::step() . '+right'; } }
trait Shares {
    private $mine = self::class;
    protected function name() { return static::class . '/' . self::class; }
    function both($o) {
        $r = $this->mine . $this->name();
        try { $r .= '<' . $o->mine . '>'; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>'; }
        try { $r .= '<' . $o->name() . '>'; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>'; }
        $f = function ($x) { try { return $x->mine; } catch (Error $e) { return $e->getMessage(); } };
        return $r . $f($this) . $f($o);
    }
}
class UsesA { use Shares; }
class UsesB { use Shares; }
class Guarded { protected $secret = 'guarded'; private $deep = 'deep'; protected function tell() { return 'told'; } static function in($f, $o) { return require $f; } }
class GuardedKid extends Guarded { static function kid($f, $o) { return require $f; } }
class Stranger { static function in($f, $o) { return require $f; } }
final class Ro {
    public function __construct(public readonly int $n, public private(set) string $s = 's', protected readonly ?array $l = null) { $this->t = $n + 1; }
    public readonly int $t;
    function with(int $n) { $c = clone $this; try { $c->n = $n; } catch (Error $e) { return $e->getMessage(); } return $c->n; }
    function set($s) { $this->s = $s; return $this->s . count($this->l ?? []); }
}
class Listed extends ArrayObject { function count(): int { return 100 + parent::count(); } }
enum Suit: string { case Up = 'u'; case Down = 'd'; const Any = self::Up; function label() { return $this->name . $this->value; } }
