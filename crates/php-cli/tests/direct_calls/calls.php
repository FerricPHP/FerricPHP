<?php
// Calls of builtins with literals and variables only: what they give, and what
// a call that reports, throws or converts shows (its frame, its line).
function show(...$v) { foreach ($v as $x) { ob_start(); var_dump($x); echo trim(preg_replace('/\s+/', ' ', ob_get_clean())), ' | '; } echo "\n"; }
set_error_handler(function ($no, $m, $f, $l) {
    $t = debug_backtrace()[1] ?? [];
    echo "[$no $m @$l ", $t['function'] ?? '-', '(', implode(',', array_map('gettype', $t['args'] ?? [])), ")] ";
    return true;
});
for ($i = 0; $i < 3; $i++) {
    // Without arguments, the result used and not.
    show(pi(), json_last_error(), preg_last_error(), date_get_last_errors(), getrandmax(), mt_getrandmax(), preg_last_error_msg());
    json_last_error(); preg_last_error(); date_get_last_errors(); pi();
    json_decode($i ? '{' : '[]'); show(json_last_error(), json_last_error_msg() === "No error");
    @preg_match('/(?:\D+|<\d+>)*[!?]/', str_repeat('foobar ', 60)); show(preg_last_error() !== 0, preg_last_error_msg()); preg_match('/a/', 'a'); show(preg_last_error());
    date_create($i ? 'nonsense at 25:61' : 'now'); $e = date_get_last_errors(); show(is_array($e) ? array_map(null, $e) : $e); $e['x'] = 1; show(isset(date_get_last_errors()['x']));
    date_create('now'); show(date_get_last_errors());
}
$a = 'Hello, World'; $b = 'hello, WORLD'; $c = 'Hello, World!'; $r = &$b; $n = null; $int = 12; $f = 1.5; $arr = [3, 'k' => 1, 2]; $o = new ArrayObject([1]); $u = "h\u{e9}llo"; $bad = "h\xe9llo";
for ($i = 0; $i < 2; $i++) {
    show(strcasecmp($a, $b), strcasecmp($a, $a), strcasecmp($a, $c), strcasecmp('a', 'B'), strcasecmp('', ''), strcasecmp("\xc4", "\xe4"), strcasecmp($r, 'HELLO, world'), strcasecmp('abcdefghijklmnopqrstuvwxyz', 'ABCDEFGHIJKLMNOPQRSTUVWXYy'), strcasecmp('abcdefghiJ', 'ABCDEFGHIk'), strcmp($a, $b), strncasecmp($a, $b, 5));
    show(strcasecmp($int, '12'), strcasecmp($n, ''), strcasecmp($f, true), strcasecmp($undefined, 'x'));
    show(get_cfg_var('nope'), get_cfg_var($a), get_cfg_var('memory_limit'), get_cfg_var(''), get_cfg_var($n), ini_get('precision'), get_cfg_var('some.list'));
    show(mb_check_encoding($u, 'UTF-8'), mb_check_encoding($bad, 'UTF-8'), mb_check_encoding($u), mb_check_encoding($bad, 'ISO-8859-1'), mb_check_encoding($arr, 'UTF-8'), mb_check_encoding(str_repeat($u, 50) . $i, 'UTF-8'), mb_check_encoding(str_repeat($u, 50) . $bad, 'UTF-8'));
    foreach (["\xed\xa0\x80", "\xf4\x90\x80\x80", "\xc0\x80", "\xe2\x82", "\xf0\x9f\x98\x80", str_repeat('a', 64) . "\xe2\x82", str_repeat("\u{1F600}", 40), str_repeat('x', 200) . "\xff" . str_repeat('x', 200)] as $s) { echo (int) mb_check_encoding($s, 'UTF-8'); } echo "\n";
    show(strlen($a), count($arr), in_array(2, $arr), array_search(2, $arr, true), implode(',', $arr), str_repeat($a, 2), trim('  x '), ucfirst($b), abs(-3), max(1, 2.5), min($arr), array_sum($arr), is_nan($f), floor($f), array_key_exists('k', $arr));
    show(array_merge($arr, $arr), array_reverse($arr), array_keys($arr), array_flip($arr), array_slice($arr, 1), array_unique($arr), explode(',', $a), str_replace('l', 'L', $a), substr_count($a, 'l'), json_encode($arr), md5($a), bin2hex($u), strrev($a), ctype_digit('12'), ctype_digit($int));
    try { show(strcasecmp($arr, 'x')); } catch (TypeError $e) { echo $e->getMessage(), ' @', $e->getLine(), ' ', $e->getTrace()[0]['function'], "\n"; }
    try { show(strcasecmp($a)); } catch (ArgumentCountError $e) { echo $e->getMessage(), ' ', count($e->getTrace()), "\n"; }
    try { show(mb_check_encoding($a, 'nope')); } catch (ValueError $e) { echo $e->getMessage(), ' ', $e->getTrace()[0]['function'], "\n"; }
    try { show(array_chunk($arr, 0)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
    try { show(json_last_error(1)); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
    $o2 = new class { function __toString() { return 'hello, world'; } }; show(strcasecmp($a, $o2));
}
// The argument is the variable itself: it is not changed, nor held on to.
$x = [1, 2]; $y = array_values($x); $y[] = 3; $z = array_merge($x, []); $z[] = 4; $k = 'str' . $int; $m = ucfirst($k); $l = strtolower($k); $l .= '!'; show($x, $y, $z, $k, $m, $l);
class D { public $v; function __construct($v) { $this->v = $v; } function __destruct() { echo "~{$this->v} "; } }
$d = [new D(1)]; array_reverse($d); $q = array_reverse($d); unset($d); echo 'held '; unset($q); echo "gone\n";
echo intltz_create_enumeration()::class, ' ', count(iterator_to_array(intltz_create_enumeration())) > 400 ? 'many' : 'few', "\n";
$it = intltz_create_enumeration(); $jt = intltz_create_enumeration(); $it->rewind(); $it->next(); $jt->rewind(); show($it->current() === $jt->current(), $it->key(), $jt->key());
