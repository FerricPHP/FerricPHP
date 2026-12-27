<?php
define('N', $_GET['n']);
spl_autoload_register(function ($c) { include_once __DIR__ . '/classes.php'; });
function state($w) {
    $late = isset(Kinds::$late) ? Kinds::$late : 'uninit';
    echo $w, ' ', json_encode([
        Kinds::$untyped, Kinds::$null, Kinds::$lit, Kinds::$arr, $late, Kinds::$typed, Kinds::$float, Kinds::$union, Kinds::$expr, Kinds::$exprs, Kinds::$obj,
        Heir::$lit, Heir::$arr, Heir::both(), Grand::$more, Grand::$lit, One::$seen, Two::$seen, OneHeir::$seen, OneHeir::$c, One::$c, One::$u, Failed::$made, count(Dies::$all),
    ]), "\n";
}
$r = $_GET['r'];
if ($r === 'reflect') {
    $c = new ReflectionClass('Grand');
    echo json_encode([$c->getStaticProperties(), $c->getDefaultProperties(), get_class_vars('Grand'), $c->getConstants(), $c->getStaticPropertyValue('lit')]), "\n";
    var_dump((new ReflectionProperty('Kinds', 'late'))->isInitialized(), (new ReflectionProperty('Kinds', 'typed'))->isInitialized());
    $c->setStaticPropertyValue('float', 9);
}
if ($r === 'dynamic') {
    foreach (['lit', 'expr', 'union', 'prot'] as $n) { echo json_encode(Grand::names($n)); }
    $c = 'Grand'; $g = new $c; echo json_encode([$g, $g::$arr, $c::$exprs, $g::OWN]), "\n";
}
state('before');
try { echo Kinds::$late; } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { Kinds::$typed = 'no'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
Kinds::$untyped = N; Kinds::$null[] = 1; Kinds::$lit .= '.'; Heir::$arr[1]['k']++; Kinds::$late = 3; Kinds::$typed[] = N; Kinds::$float += .5; Kinds::$union = 'text'; Kinds::$expr .= '#'; Kinds::$exprs['k']++;
Kinds::$obj = new Grand; Heir::$lit = [N]; Grand::$more[] = 'y'; Kinds::$obj->list['x'][] = 3;
echo Kinds::priv(), Grand::priv(), json_encode([One::hit('a'), One::hit('b'), OneHeir::hit('c'), Two::hit('d'), Counts::hit('t'), Counts::$seen]), "\n";
echo json_encode([new Ro, Ro::n(), Ro::n(), E::D, E::n(), E::n(), E::from('bx'), Failed::make()->getMessage(), Failed::make()->getCode(), new Grand]), "\n";
if ($r === 'ref') {
    $x = 'bound'; Kinds::$lit = &$x; $y = &Kinds::$arr[1]; $y['k'] = 'through'; $z = &Kinds::$late; Heir::$lit = &Kinds::$float; $x = 'changed';
    try { $z = 'text'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $z = '12'; $GLOBALS['held'] = &Kinds::$untyped; $held = ['by', 'global']; static $s; $s = &Kinds::$union; $s = 77;
}
state('after');
register_shutdown_function(function () { Kinds::$untyped = 'shutdown'; One::$seen[] = 's'; echo One::$c, "\n"; });
if ($r === 'exit' || $r === 'dtor') { Kinds::$obj = new Dies($r); $global = new Dies($r . '2'); }
if ($r === 'fatal') { Kinds::$obj = fn() => Kinds::$lit; undefined_function(Kinds::$obj); }
if ($r === 'throw') { throw Failed::make(); }
if ($r === 'error') { ini_set('memory_limit', '8M'); Kinds::$null = str_repeat('x', 1 << 30); }
