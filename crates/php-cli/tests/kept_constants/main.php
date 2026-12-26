<?php
$v = (int) $_GET['v'];
if ($v !== 3) { define('LIMIT', $v * 10); }
set_error_handler(function ($n, $m, $f, $l) { echo "<$m :$l>"; return true; });
spl_autoload_register(function ($c) { echo "<load $c>"; });
$sites = require __DIR__ . '/sites.php';
if ($v === 1) { class K { const X = 'k1'; const Y = [1]; } }
elseif ($v === 2) { class K { private const X = 'k2'; const Y = 'y' . LIMIT; } }
elseif ($v === 3) { class Other { const X = 'other' . LATE; const Y = 3; const Z = 'z'; } class_alias('Other', 'K'); define('LATE', 'late'); }
elseif ($v === 5) { enum K { case X; const Y = self::X; } }
elseif ($v === 6) { class Base { const X = 'base' . LIMIT; protected const Y = 1; } class K extends Base { const Z = LIMIT; } }
foreach ($sites as $name => $site) {
    for ($i = 0; $i < 2; $i++) {
        echo $name, ': ';
        try { echo str_replace("\n", '', var_export($site(), true)); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), ' :', $e->getLine(); }
        echo "\n";
    }
}
