<?php
$v = (int) $_GET['v'];
if ($v !== 3) { define('LIMIT', $v * 10); }
set_error_handler(function ($n, $m, $f, $l) { echo "<$m :$l>"; return true; });
spl_autoload_register(function ($c) { echo "<load $c>"; });
$sites = require __DIR__ . '/sites.php';
if ($v === 1) { class K { public static $s = 'k1'; public static $n = 1; public static $none; public static $list; } }
elseif ($v === 2) { class K { public static int $n = 2; public static string $s = 'k2'; public static ?int $none; public static array $list = [0]; } }
elseif ($v === 3) { class Other { public static $none = LATE; public static $n = 3; public static $s = 'other'; protected static $list; } class_alias('Other', 'K'); define('LATE', 'late'); }
elseif ($v === 5) { class Base { public static $n = 5; public static $s = 'base'; private static $none = 1; public static $list = []; } class K extends Base { } }
foreach ($sites as $name => $site) {
    for ($i = 0; $i < 2; $i++) {
        echo $name, ': ';
        try { echo json_encode($site()); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), ' :', $e->getLine(); }
        echo "\n";
    }
}
if ($v === 5) { echo Base::$s, ' ', json_encode((new ReflectionClass('K'))->getStaticProperties()), "\n"; }
