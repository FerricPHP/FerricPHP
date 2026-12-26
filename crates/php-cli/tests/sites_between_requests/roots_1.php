<?php
class Root extends Vault {}
class Shape {
    public $x = 'x1';
    protected $y = 'y1';
    public $z = 'z1';
    function name() { return 'shape1'; }
    function y() { return $this->y; }
}
class Magic { public $real = 'real1'; function m() { return 'm1'; } }
