<?php
// Names of properties that start like a mangled one and are none: every function that shows a
// property says so, once a call when the handler throws.
ob_start(fn ($s) => addcslashes($s, "\0"));
$n = 0;
set_error_handler(function (int $level, string $message) use (&$n) { echo "[$level] $message\n"; if ($n && !--$n) throw new Exception("from the handler: $message"); return true; });
foreach (["\0", "\0\0a", "\0ab"] as $name) {
    $v = (object) [$name => 1, 'x' => 2];
    foreach (['var_dump' => fn () => var_dump($v), 'print_r' => fn () => print_r($v), 'print_r, a string' => fn () => print_r($v, true), 'var_export' => fn () => var_export($v), 'var_export, a string' => fn () => var_export($v, true), 'debug_zval_refcount' => fn () => debug_zval_refcount($v),
        'get_object_vars' => fn () => get_object_vars($v), 'json_encode' => fn () => json_encode($v), 'array' => fn () => (array) $v,
        'serialize' => fn () => serialize($v), 'get_mangled_object_vars' => fn () => get_mangled_object_vars($v), 'var_dump of two' => fn () => var_dump([$v, 1], $v)] as $f => $c) {
        foreach ([0, 1] as $n) {
            echo '== ', json_encode($name), " $f, $n\n";
            try { $r = $c(); if ($r !== null) echo json_encode(is_array($r) ? array_keys($r) : $r), "\n"; } catch (Throwable $e) { echo "\n", get_class($e), ': ', $e->getMessage(), "\n"; }
        }
    }
}
