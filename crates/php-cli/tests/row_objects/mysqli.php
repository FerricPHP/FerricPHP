<?php
// fetch_object() writes a row as the class itself would (zend_merge_properties).
mysqli_report(MYSQLI_REPORT_ERROR | MYSQLI_REPORT_STRICT);
#[AllowDynamicProperties] class Priv { private $a = 'pa'; protected $b = 'pb'; public int $c = 0; public function __construct(public $z = 0) { echo "ctor a=", $this->a, "\n"; } }
#[AllowDynamicProperties] class Sub extends Priv {}
class Sett { private $a = 1; public function __set($n, $v) { echo "__set ", bin2hex($n), "\n"; } }
#[AllowDynamicProperties] class Stat { public static $s = 1; }
#[AllowDynamicProperties] class Ro { public readonly int $a; }
#[AllowDynamicProperties] class Typed { public int $b; }
$m = new mysqli(getenv('MYSQL_TEST_HOST'), getenv('MYSQL_TEST_USER'), getenv('MYSQL_TEST_PASSWD'), getenv('MYSQL_TEST_DB')); $m->set_charset('latin1');
function show($o) { foreach ((array)$o as $k => $v) echo gettype($k), ' ', bin2hex((string)$k), ' = ', var_export($v, true), "\n"; echo "--\n"; }
$q = "SELECT '1' AS a, 'x' AS b, '3' AS c, '4' AS `5`, '6' AS `x\xff`";
foreach (['stdClass', 'Priv', 'Sub', 'Sett', 'Stat', 'Ro', 'Typed'] as $c) { echo "$c\n"; try { show($m->query($q)->fetch_object($c)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
