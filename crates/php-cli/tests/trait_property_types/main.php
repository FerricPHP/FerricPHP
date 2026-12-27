<?php
// A trait's property of a type naming `self` or `parent`, in a class and in one that extends it.
$cases = [
    'self in both' => 'trait T { public ?self $p = null; } class A { use T; } class D extends A { use T; }',
    'self|int in both' => 'trait T { public self|int $p = 1; } class A { use T; } class D extends A { use T; }',
    'static self in both' => 'trait T { public static ?self $p = null; } class A { use T; } class D extends A { use T; }',
    'self, two names' => 'trait T { public self|B|null $p = null; } class A { use T; } class D extends A { use T; }',
    'two names' => 'class B {} class C {} trait T { public C|B|null $p = null; } class A { use T; } class D extends A { use T; }',
    'parent in both' => 'class B {} trait T { public ?parent $p = null; } class A extends B { use T; } class D extends A { use T; }',
    'two traits' => 'trait T { public ?self $p = null; } trait U { public ?self $p = null; } class A { use T; } class D extends A { use U; }',
    'another spelling' => 'trait T { public ?self $p = null; } trait U { public ?SELF $p = null; } class A { use T; } class D extends A { use U; }',
    'self in the parent only' => 'trait T { public ?self $p = null; } class A { use T; } class D extends A { public ?self $p = null; }',
    'self in the child only' => 'trait T { public ?self $p = null; } class A { public ?self $p = null; } class D extends A { use T; }',
    'the class by name' => 'trait T { public ?self $p = null; } class A { use T; } class D extends A { public ?A $p = null; }',
    'parent in the parent only' => 'class B {} trait T { public ?parent $p = null; } class A extends B { use T; } class D extends A { public ?D $p = null; }',
    'self and a method' => 'trait T { public ?self $p = null; public function m(self $o) {} } class A { use T; } class D extends A { use T; }',
    'no trait' => 'class A { public ?self $p = null; } class D extends A { public ?self $p = null; }',
];
$use = <<<'PHP'
 foreach (['A', 'D'] as $c) foreach (['A', 'D'] as $v) {
    try { if ((new ReflectionProperty($c, 'p'))->isStatic()) $c::$p = new $v; else { $o = new $c; $o->p = new $v; } echo "$c takes $v\n"; }
    catch (Error $e) { echo $e->getMessage(), "\n"; }
}
PHP;
if (isset($argv[1])) {
    eval($cases[$argv[1]] . $use);
    echo "ok\n";
    return;
}
foreach ($cases as $name => $_) {
    echo "== $name\n", str_replace(__DIR__, '', shell_exec(escapeshellarg(PHP_BINARY) . ' -n -d memory_limit=1G -d display_errors=1 -d fatal_error_backtraces=0 ' . escapeshellarg(__FILE__) . ' ' . escapeshellarg($name) . ' 2>&1'));
}
