<?php
class O
{
    public $p = 'p';
    public function p() { return $this->p; }
    public function lit() { return 1; }
    public function more() { return $this->p() . $this->lit(); }
}
$o = new O;
for ($i = 0; $i < 2; $i++) {
    echo $o->p(), $o->lit(), "\n";
    echo $o->more(), "\n";
}
