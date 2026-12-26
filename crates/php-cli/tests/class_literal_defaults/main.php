<?php
const FOUR = 4;
class Base {
    public int $i = 1;
    public float $f = 2;
    public ?float $nf = null;
    public int|float $n = 3;
    public iterable $it = [1, 2];
    public ?array $a = null;
    protected string $s = 'text';
    private bool $b = false;
    public $plain;
    public $list = ['k' => [1]];
    public float $computed = FOUR;
    public self|null $me = null;
    public mixed $m = 5;
    public int $unset;
    public static float $sf = 7.5;
    public static $count = 0;
    public static ?array $cache = null;
}
class Child extends Base {
    public int $i = 10;
    public float $f = -0;
    public string|float $sfl = 6;
}
var_dump(new Child, new Base, new Child == new Child);
var_dump(Base::$sf, Child::$count, Child::$cache);
Child::$count++;
var_dump(Base::$count);
$a = new Base; $b = new Base;
$a->list['k'][] = 2;
$defaults = (new ReflectionClass('Child'))->getDefaultProperties();
var_dump($b->list, $defaults);
class Late { public int $ok = 1; public int $bad = NAME; }
define('NAME', 'x');
try { new Late; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { new Late; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
