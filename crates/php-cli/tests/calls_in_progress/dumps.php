<?php
class P {
    public $n = 0;
    function __debugInfo() { if ($this->n++ < 1) { echo "inside: "; print_r($this); var_dump($this); } return ['q' => $this->n]; }
}
print_r(new P);
echo "\n";
var_dump(new P);
