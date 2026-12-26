<?php
class D extends P
{
    protected $x = 'x';
    private $y = 'y';
    function swap($v) { $old = [$this->x, $this->y, $this->z]; $this->x = $v; $this->y = "$v$v"; return $old; }
    function all() { return [$this->x, $this->y, $this->z, isset($this->a), isset($this->own)]; }
}
class A extends D { public $k = 'a'; }
class C extends A { public $x = 'cx'; private $y = 'cy'; }
