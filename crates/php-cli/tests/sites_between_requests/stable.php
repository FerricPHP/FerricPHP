<?php
class Vault {
    protected $secret = 's';
    private $own = 'o';
    public $open = 'p';
    protected function open() { return 'opened'; }
    function self_() { return $this->own . $this->secret; }
}
class Reader {
    public readonly int $n;
    public ?int $typed = null;
    function __construct() { $this->n = 1; }
}
trait Counts {
    private $count = 0;
    function bump() { return ++$this->count; }
}
class C1 { use Counts; public $a = 'c1a'; public $b = 'c1b'; }
class C2 { use Counts; public $b = 'c2b'; public $a = 'c2a'; }
class Par { private $p = 'par'; function p() { return $this->p; } }
class Kid extends Par { public $p = 'kid'; function kp() { return $this->p; } }
