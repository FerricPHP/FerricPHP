<?php
// __get, __set, __isset and __unset that empty the variable their object is
// in, at one op again and again (its cache knows the method from the second
// time on): the object lives until the call is over, then its destructor runs.
// (C counts no reference for __unset: nothing of $this is used after it.)
class M {
    private $log = [];
    function __construct(public int $id) { $this->log = array_fill(0, 3, "entry $id"); }
    function __get($n) { $GLOBALS['o'] = null; $GLOBALS['fill'][] = str_repeat('x', 40); return "$n of {$this->id}, " . count($this->log); }
    function __set($n, $v) { $GLOBALS['o'] = null; $GLOBALS['fill'][] = str_repeat('y', 40); echo "  set $n of {$this->id} to $v, ", count($this->log), "\n"; }
    function __isset($n) { $GLOBALS['o'] = null; return $this->id > 1; }
    function __unset($n) { echo "  unset $n of {$this->id}\n"; $GLOBALS['o'] = null; }
    function __destruct() { echo "  destroyed {$this->id}\n"; }
}
$fill = [];
echo "read\n"; for ($i = 0; $i < 4; $i++) { $o = new M($i); $v = $o->name; echo "  $v, ", gettype($o), "\n"; }
echo "write\n"; for ($i = 0; $i < 4; $i++) { $o = new M($i); $o->name = "v$i"; echo '  ', gettype($o), "\n"; }
echo "write, the result used\n"; for ($i = 0; $i < 4; $i++) { $o = new M($i); $v = $o->name = "v$i"; echo "  $v, ", gettype($o), "\n"; }
echo "isset, unset\n"; for ($i = 0; $i < 3; $i++) { $o = new M($i); echo '  ', json_encode(isset($o->name)), "\n"; $o = new M($i); unset($o->name); }
function by_reference() { global $o; for ($i = 0; $i < 4; $i++) { $o = new M($i); $v = $o->name; echo "  $v, ", gettype($o), "\n"; $o = new M($i); $o->name = "r$i"; echo '  ', gettype($o), "\n"; } }
echo "by reference\n"; by_reference();
function parameter(&$p) { for ($i = 0; $i < 3; $i++) { $p = new M($i); echo '  ', $p->name, "\n"; } }
echo "a parameter\n"; parameter($o); echo "end\n";
