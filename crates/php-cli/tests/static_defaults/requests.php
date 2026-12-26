<?php
// Served twice: a class kept from the first request is evaluated again in the second.
define('EACH', $_GET['n'] + 0); define('KIND', $_GET['n'] == 2 ? 'text' : 5);
class Conf { static float $f = EACH; static $list = [EACH, 'x']; const C = EACH * 2; public int $i = EACH; static int $k = KIND; static $plain = 1; }
class Sub extends Conf { static $own = Conf::C; }
for ($i = 0; $i < 2; $i++) try { Sub::$plain++; var_dump(Sub::$own, Conf::$f, Conf::$list, Sub::$plain, (new Conf)->i, Conf::$k); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
class Hidden { private static int $k = KIND; } class Under extends Hidden { public $p = 1; static $s = 2; } class Plain extends Hidden { public $p = 3; }
for ($i = 0; $i < 2; $i++) foreach ([fn() => Under::$s, fn() => (new Plain)->p] as $f) try { var_dump($f()); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
