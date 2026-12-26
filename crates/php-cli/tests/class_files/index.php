<?php
// Every class has a file of its own that does nothing but to declare it.
error_reporting(-1);
$before = count(get_declared_classes());
$log = [];
function short($t) {
    $r = [];
    foreach ($t as $f) {
        $r[] = ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . '@' . basename($f['file'] ?? '-') . ':' . ($f['line'] ?? '-');
    }
    return implode(' < ', $r);
}
class Loader {
    public $throw = '';
    public function load($c) {
        global $log;
        $log[] = "$c exists " . json_encode(class_exists($c, false)) . ' ' . short(debug_backtrace());
        if ($this->throw === $c) {
            $this->throw = '';
            throw new Exception("no $c today");
        }
        $f = __DIR__ . "/$c.php";
        if (is_file($f)) {
            $r = include $f;
            $log[] = "$c gave " . json_encode($r) . ' vars ' . implode(',', array_keys(get_defined_vars()));
        }
    }
}
$l = new Loader;
spl_autoload_register([$l, 'load']);
$do = $_GET['do'] ?? '';
if ($do === 'alias') {
    class OtherBase { public $of = 'other base'; public function id() { return 'other'; } }
    class_alias('OtherBase', 'Base');
}
if ($do === 'throw') {
    $l->throw = 'Marked';
    try {
        new Child;
    } catch (Exception $e) {
        echo get_class($e), ': ', $e->getMessage(), ' ', basename($e->getFile()), "\n";
    }
    var_dump(class_exists('Child', false), class_exists('Base', false));
}
if ($do === 'missing') {
    try {
        class_exists('Orphan');
    } catch (Error $e) {
        echo get_class($e), ': ', $e->getMessage(), ' ', basename($e->getFile()), ':', $e->getLine(), "\n";
    }
    var_dump(class_exists('Orphan', false));
}
if ($do === 'parent') {
    new Base;
}
if ($do === 'steps') {
    // The class is declared by its own parent's loader.
    spl_autoload_register(function ($c) {
        if ($c === 'Base' && !class_exists('Child', false)) {
            eval('class Base { public $of = "eval"; function id() { return "eval"; } }');
        }
    }, true, true);
}
$c = new Child;
echo $c->id(), ' ', $c->of, ' ', count($c), ' ', $c->t(), ' ', get_parent_class($c), ' ', implode(',', class_implements($c)), "\n";
echo implode(',', array_slice(get_declared_classes(), $before)), "\n";
echo implode(',', array_map('basename', get_included_files())), "\n";
echo implode("\n", $log), "\n";
var_dump(include_once __DIR__ . '/Child.php');
if ($do === 'hits') {
    foreach (opcache_get_status()['scripts'] as $p => $s) {
        $h[basename($p)] = $s['hits'];
    }
    ksort($h);
    echo json_encode($h), "\n";
}
if ($do === 'twice') {
    include __DIR__ . '/Child.php';
}
echo "end\n";
