<?php
// What goes on inside one unserialize(): handlers that throw, names that are
// none, enum cases.

function try_it(string $what, string $text): void
{
    echo "== $what\n";
    try {
        var_dump(unserialize($text));
    } catch (Throwable $e) {
        for (; $e; $e = $e->getPrevious()) {
            echo get_class($e), ': ', $e->getMessage(), "\n";
        }
    }
}

set_error_handler(function (int $level, string $message) {
    echo "[$level] ", addcslashes($message, "\0"), "\n";
    return true;
});

// Names. (Not with var_dump(), which has notices of its own for them.)
function named_as(string $what, string $text): void
{
    echo "== $what\n";
    try {
        $v = unserialize($text);
        foreach (is_object($v) ? (array) $v : [] as $k => $x) echo '  ', addcslashes($k, "\0"), ' => ', json_encode($x), "\n";
        echo '  ', get_debug_type($v), "\n";
    } catch (Throwable $t) {
        echo get_class($t), ': ', $t->getMessage(), "\n";
    }
}
class Few { public $a = 1; private $p = 2; }
#[AllowDynamicProperties] class Any { public $a = 1; }
class None {}
foreach (["\0", "\0\0", "\0\0a", "\0a", "\0ab", "\0Few\0p", "\0Few\0", "\0X\0y", "\0*\0", "\0*\0a", "x\0y", "\0X\0y\0z", ''] as $name) {
    foreach (['Few', 'Any', 'None', 'stdClass'] as $class) {
        named_as(addcslashes($name, "\0") . " in $class", 'O:' . strlen($class) . ":\"$class\":1:{s:" . strlen($name) . ":\"$name\";i:7;}");
    }
}

// What a handler throws comes out at the end: the rest is read, silently and
// without calls.
class Wakes
{
    public $n;
    public function __wakeup() { echo "wakeup $this->n\n"; }
    public function __destruct() { echo "destroyed $this->n\n"; }
}
class Data
{
    public int $n = 0;
    public function __unserialize(array $d): void { echo "data\n"; $this->n = 1; }
    public function __destruct() { echo "destroyed Data $this->n\n"; }
}
class Own implements Serializable
{
    public $n = 0;
    public function serialize() { return ''; }
    public function unserialize($d) { echo "own $d\n"; }
    public function __serialize(): array { return []; }
    public function __unserialize(array $d): void {}
}
spl_autoload_register(function ($class) { echo "load $class\n"; });
set_error_handler(function (int $level, string $message) {
    echo "[$level] $message\n";
    throw new Exception($message);
});
$w = fn ($n) => 'O:5:"Wakes":1:{s:1:"n";i:' . $n . ';}';
$rest = [
    'nothing' => '',
    'another' => 'i:7;S:1:"b";',
    'too large a number' => 'i:7;i:99999999999999999999;',
    'an object' => 'i:7;' . $w(2),
    'an unknown class' => 'i:7;O:7:"Unknown":0:{}i:8;' . $w(3),
    'a deprecated property' => 'i:7;O:4:"None":1:{s:1:"x";i:1;}i:8;' . $w(3),
    'an object with data' => 'i:7;O:4:"Data":0:{}',
    'a method to call' => 'i:7;C:3:"Own":2:{ab}i:8;' . $w(3),
    'a type error' => 'i:7;O:4:"Data":1:{s:1:"n";a:0:{}}',
    'an enum without a colon' => 'i:7;E:1:"X";',
    'a broken text' => 'i:7;x',
];
foreach ($rest as $what => $more) {
    $n = 2 + intdiv(substr_count($more, 'i:7;') + substr_count($more, 'i:8;') + ($more === '' ? 0 : 1) + substr_count($more, 'i:8;'), 2);
    $n = $more === '' ? 2 : (str_contains($more, 'i:8;') ? 4 : 3);
    try_it("S, then $what", "a:$n:{i:0;" . $w(1) . 'i:1;S:1:"a";' . $more . '}');
}
try_it('S, then more text', 'S:1:"a";x');

echo "-- a handler throws, then the text names classes nobody has\n";
spl_autoload_register(function ($c) { echo "  asked for $c\n"; if ($c === 'Late') { eval('class Late {}'); } });
function named($what, $text) {
    set_error_handler(function ($no, $msg) { echo "  $msg\n"; throw new ErrorException('thrown'); });
    echo "$what\n";
    try { var_dump(unserialize($text)); } catch (Throwable $t) { echo '  ', $t::class, ': ', $t->getMessage(), "\n"; }
    restore_error_handler();
}
$S = 'i:0;S:1:"a";i:1;';
foreach (['an object' => 'O:6:"Nobody":0:{}', 'an own format' => 'C:6:"Nobody":1:{a}', 'a case' => 'E:8:"Nobody:A";', 'one a loader has' => 'O:4:"Late":0:{}'] as $what => $more) {
    named("$what", "a:2:{{$S}$more}");
    named("$what, asked before", "a:2:{i:0;{$more}i:1;S:1:\"a\";}");
}
ini_set('unserialize_callback_func', 'nobody_else'); function nobody_else($c) { echo "  callback for $c\n"; }
named('with a callback', "a:2:{{$S}O:6:\"Nobody\":0:{}}");
named('the callback, then another', 'a:2:{i:0;O:6:"Nobody":0:{}i:1;O:6:"Nobody":0:{}}');
