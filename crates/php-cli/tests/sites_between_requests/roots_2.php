<?php
class Root {}
class Shape {
    public $z = 'z2';
    public $y = 'y2';
    private $x = 'x2';
    private function name() { return 'private2'; }
    function __call($n, $a) { return "__call($n)"; }
    function __get($n) { return "__get($n)"; }
    function y() { return $this->y; }
}
class Magic {
    function __get($n) { return "__get($n)"; }
    function __call($n, $a) { return "__call($n)"; }
}
