<?php
class W {
    public $context; public $name; public $read = 0; static $open = [];
    function stream_open($p, $m, $o, &$x) { $this->name = $p; return true; }
    function stream_read($n) {
        if ($this->read++) return '';
        foreach ([1, 2] as $i) {
            if (Fiber::getCurrent()) Fiber::suspend();
            if (isset(self::$open[$this->name])) { echo $this->name, ' '; var_dump(@fclose(self::$open[$this->name])); }
        }
        return 'data';
    }
    function stream_eof() { return $this->read > 0; }
    function stream_stat() { return []; }
    function unlink($p) { $this->name = $p; return true; }
    function __destruct() { echo "released $this->name\n"; }
}
stream_wrapper_register('wr', 'W');
class Fl extends php_user_filter {
    function filter($in, $out, &$consumed, bool $closing): int {
        while ($b = stream_bucket_make_writeable($in)) {
            Fiber::suspend();
            echo $this->params, ' ';
            var_dump(@stream_filter_remove($GLOBALS['filters'][$this->params]));
            $consumed += $b->datalen;
            stream_bucket_append($out, $b);
        }
        return PSFS_PASS_ON;
    }
}
stream_filter_register('fl', 'Fl');
$end = function ($fs, $order) { foreach (str_split($order) as $k) if ($fs[$k]->isSuspended()) $fs[$k]->resume(); };
foreach (['0011', '0101', '1010', '1100'] as $order) {
    echo "== a stream in its own method, $order\n";
    foreach (['wr://a', 'wr://b'] as $p) W::$open[$p] = fopen($p, 'r');
    $fs = array_map(fn($h) => new Fiber(function () use ($h) { var_dump(fread($h, 4)); }), array_values(W::$open));
    foreach ($fs as $f) $f->start();
    $end($fs, $order);
    W::$open = [];
    unset($fs, $f);
    echo "== filters, $order\n";
    $filters = $handles = [];
    foreach (['p', 'q'] as $k) { $handles[$k] = fopen('php://memory', 'w+'); $filters[$k] = stream_filter_append($handles[$k], 'fl', STREAM_FILTER_WRITE, $k); }
    $fs = array_map(fn($k) => new Fiber(function () use ($k, $handles) { fwrite($handles[$k], "abc$k"); fwrite($handles[$k], 'def'); }), ['p', 'q']);
    foreach ($fs as $f) $f->start();
    $end($fs, $order);
    foreach ($handles as $h) { rewind($h); echo stream_get_contents($h), "\n"; }
}
