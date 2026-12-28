<?php
class W {
    public $context; public $name; public $read = 0;
    function stream_open($p, $m, $o, &$x) { $this->name = $p; return true; }
    function stream_read($n) { if ($this->read++) return ''; Fiber::suspend(); return 'data'; }
    function stream_eof() { return $this->read > 0; }
    function stream_stat() { return []; }
    function unlink($p) { $this->name = $p; return true; }
    function __destruct() { echo "released $this->name\n"; }
}
stream_wrapper_register('wr', 'W');
foreach (['01', '10'] as $order) {
    echo "== whole files, $order\n";
    $fs = array_map(fn($p) => new Fiber(function () use ($p) { var_dump(file_get_contents($p)); }), ['wr://c', 'wr://d']);
    foreach ($fs as $f) $f->start();
    unlink('wr://u');
    echo "unlinked\n";
    foreach (str_split($order) as $k) $fs[$k]->resume();
    unlink('wr://v');
    echo "unlinked\n";
}
