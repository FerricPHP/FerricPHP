<?php // errors of ReflectionProperty's methods for lazy properties, and of references to hooked properties
function t($name, $f) { echo $name, ': '; try { echo json_encode($f()), "\n"; } catch (Throwable $e) { for (; $e; $e = $e->getPrevious()) echo $e::class, ': ', $e->getMessage(), "\n"; } }
class A { public $p = 1; }
class B extends A {}
$p = new ReflectionProperty('A', 'p');
foreach (['isLazy' => [], 'skipLazyInitialization' => [], 'setRawValueWithoutLazyInitialization' => [1]] as $m => $more) {
    foreach (['null' => null, 'int' => 1, 'string' => 'A', 'array' => [], 'other class' => new stdClass, 'closure' => fn() => 1, 'child' => new B] as $k => $v) t("$m, $k", fn() => $p->$m($v, ...$more));
    t("$m, no argument", fn() => $p->$m());
    t("$m, one more", fn() => $p->$m(new A, 1, 2));
    t("$m, named", fn() => $p->$m(...["object" => 5], ...($more ? ["value" => 1] : [])));
    echo new ReflectionMethod('ReflectionProperty', $m)->getParameters()[0], "\n";
}
class H {
    public $value = 1;
    public $get { get => 5; }
    public $object { get => $this; }
    public $throws { get { throw new Exception('from the hook'); } }
    public $set { set { echo "(set)"; } }
    public $both = 1 { get => $this->both; set => $value; }
    public $byref { &get => $this->value; }
}
foreach (['get', 'object', 'throws', 'set', 'both', 'byref'] as $n) {
    t("\$o->$n = &\$x", function () use ($n) { $x = 1; $o = new H; $o->$n = &$x; return $x; });
    t("\$x = &\$o->$n", function () use ($n) { $o = new H; $x = &$o->$n; $x = 2; return $o->value; });
    t("\$o->{$n}[] = 1", function () use ($n) { $o = new H; $o->$n[] = 1; return $o->value; });
}
