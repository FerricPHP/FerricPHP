<?php
// The properties of an incomplete object as foreach shows them, and its class name: once that is a
// reference, php_lookup_class_name() finds none.
function name(string $msg): string { return preg_replace('/^.*definition "(\w+)".*$/', 'name $1', $msg); }
set_error_handler(function ($no, $msg) { echo "  [$no] ", name($msg), "\n"; return true; });
$gone = unserialize("O:4:\"Gone\":4:{s:1:\"a\";i:1;s:4:\"\0*\0b\";s:1:\"x\";s:7:\"\0Gone\0c\";a:1:{i:0;i:2;}i:5;N;}");
echo $gone::class, "\n";
foreach ($gone as $k => $v) { echo '  ', var_export($k, true), ' => ', json_encode($v), "\n"; }
foreach ($gone as $k => &$r) { echo '  by reference ', var_export($k, true), ' => ', json_encode($r), "\n"; if ($k === 'a') { $r = 7; } }
unset($r);
foreach ($gone as $v) { echo '  ', json_encode($v), "\n"; break; }
echo $gone->a ?? 'unset', "\n";
echo serialize($gone) === "O:4:\"Gone\":4:{s:1:\"a\";i:7;s:4:\"\0*\0b\";s:1:\"x\";s:7:\"\0Gone\0c\";a:1:{i:0;i:2;}i:5;N;}" ? "same\n" : str_replace("\0", '~', serialize($gone)) . "\n";

$mk = fn () => unserialize('O:4:"Gone":1:{s:1:"a";i:1;}');
foreach (['still referred to' => true, 'the reference gone' => false] as $label => $keep) {
    echo $label, "\n"; $o = $mk(); foreach ($o as &$r) { break; } if (!$keep) unset($r);
    echo '  ', serialize($o), "\n"; $o->a; isset($o->a);
    try { $o->a = 1; } catch (Error $e) { echo '  ', name($e->getMessage()), "\n"; }
    try { $o->m(); } catch (Error $e) { echo '  ', name($e->getMessage()), "\n"; }
    try { unset($o->a); } catch (Error $e) { echo '  ', name($e->getMessage()), "\n"; }
    var_dump(unserialize(serialize([$o, 1])) == [$o, 1]); unset($r);
}
$n = 5; $o = $mk(); foreach ($o as &$r) { $r = 5; break; } unset($r); echo serialize($o), "\n"; $o->a;
$c = clone $mk(); echo serialize($c), "\n"; $o = $mk(); $k = clone $o; foreach ($o as &$r) { break; } unset($r); $k2 = clone $o; echo serialize($k2), ' ', serialize($k), "\n";
