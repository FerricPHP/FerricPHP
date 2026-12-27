<?php
// A class extending an uncloneable internal class has its parent's object
// handlers, without clone_obj: clone says so by the class's own name,
// whatever __clone() it has or inherits, and isCloneable() agrees.
function t(string $label, callable $make) {
    try { $o = $make(); } catch (Throwable $e) { echo "$label: make ", get_class($e), ': ', $e->getMessage(), "\n"; return; }
    try { $c = clone $o; echo "$label: cloned ", get_class($c), "\n"; }
    catch (Throwable $e) { echo "$label: ", get_class($e), ': ', $e->getMessage(), "\n"; }
    $rc = new ReflectionClass($o);
    echo "$label: isCloneable ", var_export($rc->isCloneable(), true), "\n";
}
class K { function m() {} }
class MyRC extends ReflectionClass {}
class MyRC2 extends ReflectionClass { public function __clone(): void { echo "user __clone\n"; } }
class MyRO extends ReflectionObject {}
class MyRM extends ReflectionMethod {}
class MyRF extends ReflectionFunction {}
class MyRP extends ReflectionProperty {}
class MyRPa extends ReflectionParameter {}
class MyRCC extends ReflectionClassConstant {}
class MyRE extends ReflectionExtension {}
class MyRNT extends ReflectionNamedType {}
class MyPDO extends PDO {}
class MyXW extends XMLWriter {}
class MyXR extends XMLReader {}
class MySXI extends SplFixedArray {}
class MyIt extends ArrayIterator {}
class MyDT extends DateTime {}
class MyZip extends ZipArchive {}
class MyXSL extends XSLTProcessor {}
class MyColl extends Collator {}
class MyDOMX extends DOMXPath {}
class MyTr extends Transliterator {}
t('RC', fn() => new ReflectionClass('K'));
t('MyRC', fn() => new MyRC('K'));
t('MyRC2', fn() => new MyRC2('K'));
t('MyRO', fn() => new MyRO(new K));
t('MyRM', fn() => new MyRM('K', 'm'));
t('MyRF', fn() => new MyRF('strlen'));
t('MyRP', fn() => new MyRP('Exception', 'message'));
t('MyRPa', fn() => new MyRPa('strlen', 0));
t('MyRCC', fn() => new MyRCC('ReflectionClass', 'IS_FINAL'));
t('MyRE', fn() => new MyRE('standard'));
t('MyRNT', fn() => (new ReflectionClass('MyRNT'))->newInstanceWithoutConstructor());
t('MyXW', fn() => new MyXW);
t('MyXR', fn() => new MyXR);
t('MySXI', fn() => new MySXI(2));
t('MyIt', fn() => new MyIt([1]));
t('MyDT', fn() => new MyDT('2020-01-01'));
t('MyZip', fn() => new MyZip);
t('MyXSL', fn() => new MyXSL);
t('MyColl', fn() => new MyColl('en'));
t('MyDOMX', fn() => new MyDOMX(new DOMDocument));
t('MyTr', fn() => (new ReflectionClass('MyTr'))->newInstanceWithoutConstructor());
t('Gen', fn() => (function () { yield 1; })());
t('Fiber', fn() => new Fiber(fn() => 1));
t('WeakRef', fn() => WeakReference::create(new K));
t('WeakMap', fn() => new WeakMap);
t('Closure', fn() => fn() => 1);
// By the function, and with an argument list.
try { var_dump(clone(new MyRC('K'))); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { $x = new MyRM('K', 'm'); $y = clone($x, []); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { $f = clone(...); $f(new MyRC('K')); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { array_map('clone', [new MyRO(new K)]); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
// Inside the class: the private method is not what stops it.
class In extends ReflectionClass { function dup() { return clone $this; } }
try { (new In('K'))->dup(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
abstract class Abs extends ReflectionClass {}
var_dump((new ReflectionClass('Abs'))->isCloneable(), (new ReflectionClass('MyRC'))->isCloneable(), (new ReflectionClass('MyRC2'))->isCloneable(), (new ReflectionClass('In'))->isCloneable());
echo "end\n";
