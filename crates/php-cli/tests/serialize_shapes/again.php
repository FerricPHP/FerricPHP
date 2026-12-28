<?php
// Texts something has to be said about: what user code sees meanwhile. The
// handles, the outer call's values (which an unserialize() in an error
// handler can ask for), and how often each class is asked for.
class Plain { public $a = 1; protected $b; public int $n = 0; }
class Gone1 { function __destruct() { echo "  destructor ", spl_object_id($this), "\n"; } public $x; }
class Reads implements Serializable { public $d; function serialize() { return serialize($this->d); } function unserialize($s) { echo "  Reads: "; $this->d = unserialize($s); var_dump($this->d); } }
class Computed { const N = 'n'; public $v = self::N . Late::PART; }
#[AllowDynamicProperties] class Open {}
function handles($label) { $o = [new stdClass, new stdClass, new stdClass]; echo "  $label ", implode(' ', array_map(spl_object_id(...), $o)), "\n"; }
set_error_handler(function ($no, $msg) {
    echo "  [$no] $msg\n"; handles('in the handler');
    foreach (['a:1:{i:0;r:2;}', 'a:1:{i:0;R:3;}'] as $t) { $v = @unserialize($t); var_dump($v); unset($v); }
    return true;
});
$made = [];
spl_autoload_register(function ($c) {
    global $made; echo "  load $c\n"; handles('in the loader');
    if ($c !== 'Cased') { var_dump(@unserialize('r:1;')); } // (8.5 forgets the lock for an enum.)
    if ($c === 'Late') { $made[] = new stdClass; eval('class Late { const PART = "part"; public $p; }'); }
    if ($c === 'Two') { eval('class Two {} class Nobody { public $later = true; }'); }
    if ($c === 'Thrown') { throw new Exception('not this one'); }
    if ($c === 'Cased') { eval('enum Cased: int { case A = 1; case B = 1 + 1; }'); }
});
function show($label, $text, ...$options) {
    global $made; echo "$label\n";
    try { $v = unserialize($text, ...$options); var_dump($v); } catch (Throwable $t) { echo '  ', $t::class, ': ', $t->getMessage(), "\n"; }
    handles('then'); unset($v, $t); handles('after'); $made = [];
}
$new = 's:3:"new";i:1;';
show('a deprecation after two objects', 'a:4:{i:0;O:5:"Plain":1:{s:1:"n";i:5;}i:1;O:4:"Open":1:{s:1:"q";i:1;}i:2;O:5:"Plain":2:{s:1:"a";i:7;' . $new . '}i:3;r:2;}');
show('a deprecation after a loader made an object', 'a:4:{i:0;O:5:"Plain":0:{}i:1;O:4:"Late":0:{}i:2;O:4:"Late":0:{}i:3;O:5:"Plain":1:{' . $new . '}}');
show('a class nobody has, twice, then a deprecation', 'a:4:{i:0;O:6:"Nobody":1:{s:1:"a";i:1;}i:1;O:6:"Nobody":0:{}i:2;O:5:"Plain":1:{' . $new . '}i:3;O:6:"Nobody":0:{}}');
show('a class nobody has at first', 'a:4:{i:0;O:6:"Nobody":0:{}i:1;O:3:"Two":0:{}i:2;O:6:"Nobody":0:{}i:3;O:5:"Plain":1:{' . $new . '}}');
show('a loader that throws', 'a:3:{i:0;O:5:"Gone1":0:{}i:1;O:6:"Thrown":0:{}i:2;i:1;}');
show('the cases of an enum, then a deprecation', 'a:4:{i:0;E:7:"Cased:B";i:1;O:5:"Plain":1:{' . $new . '}i:2;E:7:"Cased:A";i:3;r:2;}');
show('no such case', 'a:3:{i:0;O:5:"Gone1":0:{}i:1;E:9:"Cased:Non";i:2;i:1;}');
show('defaults that load a class', 'a:2:{i:0;O:5:"Plain":0:{}i:1;O:8:"Computed":0:{}}');
show('malformed after objects with destructors', 'a:3:{i:0;O:5:"Gone1":1:{s:1:"x";O:5:"Gone1":0:{}}i:1;O:5:"Gone1":0:{}i:2;x}');
show('a wrong type after objects with destructors', 'a:3:{i:0;O:5:"Gone1":0:{}i:1;O:5:"Plain":1:{s:1:"n";s:1:"x";}i:2;i:1;}');
show('more after the end', 'a:2:{i:0;O:5:"Gone1":0:{}i:1;r:2;} ');
show('an unserialize() inside, without the lock', 'a:3:{i:0;O:5:"Plain":0:{}i:1;C:5:"Reads":22:{a:2:{i:0;r:2;i:1;i:3;}}i:2;r:4;}');
show('references', 'a:5:{i:0;O:5:"Plain":2:{s:1:"a";a:1:{i:0;R:1;}s:1:"n";i:3;}i:1;R:4;i:2;R:5;i:3;r:2;i:4;R:7;}');
show('a reference a type refuses', 'a:3:{i:0;s:1:"x";i:1;O:5:"Plain":1:{s:1:"n";R:2;}i:2;i:1;}');
show('typed references', 'a:3:{i:0;i:5;i:1;O:5:"Plain":1:{s:1:"n";R:2;}i:2;R:2;}');
$v = unserialize('a:3:{i:0;i:5;i:1;O:5:"Plain":1:{s:1:"n";R:2;}i:2;R:2;}'); try { $v[0] = 'text'; } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
show('too deep after objects', 'a:2:{i:0;O:5:"Gone1":0:{}i:1;O:5:"Plain":1:{s:1:"a";a:1:{i:0;i:1;}}}', ['max_depth' => 2]);
show('a class not allowed, then a deprecation', 'a:3:{i:0;O:5:"Gone1":1:{s:1:"x";i:1;}i:1;O:4:"None":0:{}i:2;O:5:"Plain":1:{' . $new . '}}', ['allowed_classes' => ['plain']]);
ini_set('unserialize_callback_func', 'ask'); function ask($c) { echo "  asked for $c\n"; handles('in the callback'); if ($c === 'Ask1') { eval('class Ask1 { public $x; }'); } }
show('the callback', 'a:4:{i:0;O:5:"Plain":0:{}i:1;O:4:"Ask1":0:{}i:2;O:4:"Ask2":0:{}i:3;O:4:"Ask1":0:{}}');
// What an unserialize() in the handler returned or looked at stays part of the texts read later.
restore_error_handler(); ini_set('unserialize_callback_func', '');
$steps = []; set_error_handler(function ($no, $msg) use (&$steps) { static $kept = []; echo "  $msg\n"; foreach (array_shift($steps) ?? [] as $t) { if ($t instanceof Closure) { $t($kept); continue; } $kept[] = $v = @unserialize($t); echo "  $t "; var_dump($v); unset($v); } if (!$steps) { $kept = []; } return true; });
function steps($label, $text, ...$do) { global $steps; $steps = $do; echo "$label\n"; $v = unserialize($text); var_dump($v); unset($v); }
$open = 'O:5:"Plain":3:{s:1:"n";i:5;s:1:"a";a:2:{i:0;i:7;s:1:"k";a:1:{i:0;s:1:"x";}}s:3:"new";O:4:"Open":1:{s:1:"q";i:8;}}';
steps('looked at, then referred to', 'a:4:{i:0;' . $open . 'i:1;R:3;i:2;R:5;i:3;R:7;}', ['r:2;']);
steps('looked at twice, then referred to', 'a:4:{i:0;' . $open . 'i:1;' . $open . 'i:2;R:3;i:3;R:7;}', ['r:2;'], ['r:2;', 'a:2:{i:0;R:3;i:1;r:2;}']);
steps('changed by the handler', 'a:4:{i:0;' . $open . 'i:1;R:3;i:2;R:5;i:3;R:4;}', ['a:1:{i:0;r:2;}', function ($kept) { $o = end($kept)[0]; $o->n = 55; $o->a[0] = 77; }]);
steps('taken away by the handler', 'a:3:{i:0;' . $open . 'i:1;r:2;i:2;i:1;}', ['a:1:{i:0;r:2;}', function ($kept) { $o = end($kept)[0]; $o->a = null; }]);
steps('one joined call after another', 'a:2:{i:0;' . $open . 'i:1;i:2;}', ['a:2:{i:0;i:41;i:1;O:4:"Open":1:{s:1:"z";i:42;}}', 'a:2:{i:0;R:9;i:1;r:10;}', 'a:2:{i:0;R:12;i:1;R:12;}']);
