<?php
// Data of the number classes with a reference in it, which C refuses: it reads the element without
// ZVAL_DEREF.
set_error_handler(function ($no, $msg) { echo "  [$no] $msg\n"; return true; });
function show(string $label, string $text): void {
    echo $label, ': ';
    try {
        $v = unserialize($text);
        echo is_array($v) ? implode(' | ', array_map(fn ($x) => is_object($x) ? $x::class . ' ' . $x : var_export($x, true), $v)) : get_debug_type($v), "\n";
    } catch (Throwable $e) {
        echo $e::class, ': ', $e->getMessage(), "\n";
    }
}
show('GMP', 'a:2:{i:0;s:2:"1f";i:1;O:3:"GMP":1:{i:0;s:2:"1f";}}');
show('GMP, the number a reference', 'a:2:{i:0;s:2:"1f";i:1;O:3:"GMP":1:{i:0;R:2;}}');
show('GMP, referred to later', 'a:2:{i:0;O:3:"GMP":1:{i:0;s:2:"1f";}i:1;R:3;}');
show('GMP, its properties', 'a:2:{i:0;a:0:{}i:1;O:3:"GMP":2:{i:0;s:1:"5";i:1;a:0:{}}}');
show('GMP, its properties a reference', 'a:2:{i:0;a:0:{}i:1;O:3:"GMP":2:{i:0;s:1:"5";i:1;R:2;}}');
show('Number', 'a:2:{i:0;s:4:"1.50";i:1;O:13:"BcMath\Number":1:{s:5:"value";s:4:"1.50";}}');
show('Number, the value a reference', 'a:2:{i:0;s:4:"1.50";i:1;O:13:"BcMath\Number":1:{s:5:"value";R:2;}}');
show('Number, referred to later', 'a:2:{i:0;O:13:"BcMath\Number":1:{s:5:"value";s:4:"1.50";}i:1;R:3;}');
show('Number without a value', 'O:13:"BcMath\Number":0:{}');
