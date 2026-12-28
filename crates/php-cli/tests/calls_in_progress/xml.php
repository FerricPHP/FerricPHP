<?php
libxml_set_external_entity_loader(function ($p, $s, $c) {
    if (Fiber::getCurrent()) Fiber::suspend();
    $f = fopen('php://memory', 'w+');
    fwrite($f, '<!ELEMENT a ANY><!ENTITY e "entity of ' . basename($s) . '">');
    rewind($f);
    return $f;
});
set_error_handler(function ($n, $m) { echo "  $m\n"; return true; });
$text = fn($s, $end) => "<!DOCTYPE a SYSTEM '$s'><a>&e;</a>$end";
$docs = [
    function () use ($text) { $d = new DOMDocument; var_dump($d->loadXML($text('first', ''), LIBXML_DTDLOAD | LIBXML_NOENT)); echo $d->documentElement->textContent, "\n"; },
    function () use ($text) { $d = simplexml_load_string($text('second', ''), null, LIBXML_DTDLOAD | LIBXML_NOENT); echo $d, "\n"; },
    function () use ($text) { $d = new DOMDocument; var_dump($d->loadXML($text('third', '<junk/>'), LIBXML_DTDLOAD | LIBXML_NOENT)); },
];
foreach ([[0, 1, 2], [2, 1, 0], [1, 2, 0], [1, 0, 2], [0, 2, 1]] as $order) {
    echo "== fibers end ", implode($order), "\n";
    $fs = array_map(fn($f) => new Fiber($f), $docs);
    foreach ($fs as $f) $f->start();
    $d = new DOMDocument;
    var_dump($d->loadXML('<a></b>'));
    foreach ($order as $k) $fs[$k]->resume();
    var_dump(simplexml_load_string('<a></b>'));
}
