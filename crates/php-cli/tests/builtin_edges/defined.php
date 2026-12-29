<?php
namespace App;
interface HasLimit { const LIMIT = 10; }
class Base implements HasLimit {
    public const OPEN = 1; protected const HALF = 2; private const OWN = 3; const SUM = self::OPEN + 4; const BAD = \NOT_THERE; const LOOP = self::LOOP;
    static function ask($n) { return defined($n); }
    static function late() { return [defined('static::HALF'), defined('self::OWN'), defined('STATIC::MORE'), defined('parent::OPEN')]; }
}
class Child extends Base {
    const MORE = 5;
    static function up() { return [defined('parent::HALF'), defined('parent::OWN'), defined('self::HALF'), defined('Self::OWN')]; }
}
trait Tool { const T = 1; static function t() { return defined('self::T'); } }
class Uses { use Tool; }
enum Suit: string { case Hearts = 'H'; const Wild = self::Hearts; }
const HERE = 1;
spl_autoload_register(function ($c) { echo "[load $c]"; if ($c === 'App\Later') { eval('namespace App; class Later { const X = 1; }'); } if ($c === 'App\Breaks') throw new \LogicException('no'); });
function show($f) { try { $r = $f(); echo is_array($r) ? implode(' ', array_map('var_export', $r, array_fill(0, count($r), true))) : var_export($r, true), "\n"; } catch (\Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; foreach ($e->getTrace() as $t) echo '  ', $t['class'] ?? '', $t['type'] ?? '', $t['function'], "\n"; } }
foreach (['App\Base::OPEN', '\App\Base::OPEN', 'app\bAsE::OPEN', 'App\Base::open', 'App\Base::HALF', 'App\Base::OWN', 'App\Child::OPEN', 'App\Child::OWN', 'App\Child::LIMIT', 'App\HasLimit::LIMIT', 'App\Base::SUM', 'App\Base::NONE',
  'App\Base::BAD', 'App\Base::BAD', 'App\Base::LOOP', 'App\Tool::T', 'App\Uses::T', 'App\Suit::Hearts', 'App\Suit::Wild', 'App\Suit::hearts', 'App\Base::class', 'App\Later::X', 'App\Later::Y', 'App\Breaks::X', 'App\Never::X', 'App\Never::X',
  'App\Base:::OPEN', 'App\Base::OPEN::OPEN', 'App\Nope:::OPEN', 'App\Nope::A::B', 'App\Base::', '::OPEN', '::', ':', '', '\\', 'App\Base:OPEN', 'App\Nope::A:B', "App\\Base::OPEN\0", 'App\HERE', '\App\HERE', 'app\HERE', 'App\here', 'PHP_VERSION', '\PHP_VERSION', 'php_version', 'true', 'TRUE', 'E_ALL', 'M_PI', '\\\\App\Base::OPEN',
  'self::OPEN', 'parent::OPEN', 'static::OPEN', 'App\DateTimeInterface::ATOM', 'DateTime::ATOM', 'Closure::X'] as $n) { echo addcslashes($n, "\0"), ' '; show(fn() => \defined($n)); }
show(fn() => Base::ask('self::OWN')); show(fn() => Base::ask('App\Base::OWN')); show(fn() => Base::ask('App\Child::HALF')); show(fn() => Child::ask('static::MORE'));
show(fn() => Child::late()); show(fn() => Child::up()); show(fn() => Base::late()); show(fn() => Uses::t()); show(fn() => array_map('defined', ['App\Base::OPEN', 'App\Base::HALF', 'E_ALL']));
$n = 'App\Base::OPEN'; $r = &$n; show(fn() => \defined($r)); show(fn() => \defined(constant_name: 'App\Base::OPEN')); show(fn() => \defined(1.5)); show(fn() => \defined([])); show(fn() => \defined(null)); show(fn() => \defined());
show(fn() => \defined(new class { function __toString() { return 'App\Base::OPEN'; } }));
foreach (['App\Base::OPEN', 'App\Base:::OPEN', 'App\Nope::A::B', 'App\Base::BAD', 'App\Base:OPEN', 'App\Base::NONE', 'App\Suit::Hearts'] as $n) { echo "constant $n "; show(fn() => \constant($n)); }
if (\defined('App\Base::OPEN')) echo "plain\n"; $o = \defined('App\Base::SUM'); var_dump($o, \defined('App\Base::HALF'), \defined('App\Child::LIMIT'));
echo "== constant() names the class as it was written\n";
foreach (['app\base::NONE', '\app\base::NONE', 'app\base::HALF', 'App\Base::OWN', 'app\child::OWN', 'App\Base::class', 'app\base::CLASS', 'app\tool::T', 'App\Tool::NONE', 'app\suit::Spades', 'app\haslimit::LIMIT', "App\\Base::N\0E", "HERE\0x", 'App\None', '\App\None', 'app\base::LOOP'] as $n) { echo str_replace("\0", '~', $n), ' '; ob_start(); show(fn() => \constant($n)); echo str_replace("\0", '~', ob_get_clean()); }
class Asks extends Base { const LAST = 1; static function all() { foreach (['self::NONE', 'SELF::OPEN', 'self::OWN', 'parent::OWN', 'Parent::NONE', 'static::NONE', 'STATIC::HALF', 'static::LAST', 'parent::class', '\self::HALF'] as $n) { echo $n, ' '; show(fn() => \constant($n)); } } }
Asks::all();
