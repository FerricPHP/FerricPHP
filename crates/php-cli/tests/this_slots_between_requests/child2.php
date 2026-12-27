<?php
class B extends D { public $own = 'b'; protected $x = 'bx' { get => "($this->x)"; set($v) { echo "set\n"; $this->x = $v; } } }
