<?php // objects a preload script leaves everywhere one can stay
enum Suit { case Hearts; case Spades; const Trump = self::Spades; }
class Box {
    public static $one, $fiber; public static array $list = []; public static ?Closure $f = null; public $suit = Suit::Hearts, $self;
    static function memo() { static $v; return $v ??= new stdClass; }
    static function gen($o) { try { yield $o; yield 2; } finally { } }
    function __destruct() { }
}
class Small extends Box { }
function counter() { static $o; $o ??= new ArrayObject; $o[] = 1; return count($o); }
$box = new Box; $box->self = $box;
Small::$one = $box; Box::$f = function () use ($box) { return $box; };
Box::$list = [new Small, Box::gen(new stdClass), Suit::Trump, new WeakMap]; Box::$list[1]->current(); Box::$list[3][$box] = new stdClass;
Box::$fiber = new Fiber(function ($o) { try { Fiber::suspend($o); } finally { counter(); } }); Box::$fiber->start(new stdClass);
Box::memo(); counter(); counter();
define('KEPT', new stdClass);
set_error_handler([new Small, 'memo']); spl_autoload_register(fn() => false);
for ($i = 0; $i < 12000; $i++) { $c = new stdClass; $c->c = $c; }
