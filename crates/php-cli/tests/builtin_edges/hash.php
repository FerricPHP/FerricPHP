<?php
$data = ['', 'a', 'abc', str_repeat('x', 16), str_repeat('ab', 64), str_repeat('q', 240), str_repeat('q', 241), str_repeat('0123456789', 103), str_repeat('z', 5000)];
foreach (['xxh32', 'xxh64', 'xxh3', 'xxh128', 'XXH128', 'murmur3a', 'murmur3c', 'murmur3f', 'crc32b', 'md5', 'sha256'] as $a) { foreach ($data as $d) echo $a, ' ', strlen($d), ' ', hash($a, $d), ' ', bin2hex(hash($a, $d, true)), ' ', hash($a, $d, false, []) === hash($a, $d) ? 'same' : 'OTHER', "\n";
  $c = hash_init($a); foreach ($data as $d) hash_update($c, $d); echo $a, ' stream ', hash_final($c), ' ', hash($a, implode('', $data)), "\n"; }
function show($f) { try { $v = $f(); var_dump(is_string($v) && !preg_match('//u', $v) ? bin2hex($v) : $v); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
set_error_handler(function ($n, $m) { echo "[$n $m]\n"; return true; });
foreach (['xxh32', 'xxh3', 'xxh128', 'murmur3f'] as $a) { show(fn() => hash($a, 'abc', false, ['seed' => 5])); show(fn() => hash($a, 'abc', options: ['seed' => 'x'])); }
show(fn() => hash('xxh128', 'abc', false, ['secret' => str_repeat('k', 200)])); show(fn() => hash('xxh128', 'abc', false, ['secret' => 'k'])); show(fn() => hash('xxh3', 'abc', false, ['secret' => str_repeat('k', 200), 'seed' => 1]));
show(fn() => hash('nope', 'abc')); show(fn() => hash('', 'abc')); show(fn() => hash('xxh128')); show(fn() => hash('xxh128', [])); show(fn() => hash('xxh128', 12)); show(fn() => hash('xxh128', null)); show(fn() => hash('xxh128', 'a', 1)); show(fn() => hash('xxh128', 'a', 'yes')); show(fn() => hash('xxh128', 'a', null));
$s = 'abc'; $r = &$s; show(fn() => hash('xxh128', $r)); show(fn() => hash(data: 'abc', algo: 'xxh128')); show(fn() => array_map('hash', ['xxh3', 'xxh128'], ['a', 'b'])); show(fn() => hash('xxh128', new class { function __toString() { return 'abc'; } }));
