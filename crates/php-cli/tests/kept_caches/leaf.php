<?php
class Leaf extends Base { function all() { return [$this->a, $this->n]; } function peek($o) { return $o->prot; } function poke($o) { $o->prot = 'set'; return $this->peek($o); } }
