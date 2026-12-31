<?php
// `children` and `classList`: made once, kept by the element, and a cycle
// for the collector in the case of `children`.
class El extends Dom\Element { function __destruct() { echo '~', $this->localName, ' '; } }
function doc(bool $told = true) {
    $d = Dom\XMLDocument::createFromString('<r class="a b"><x/><y/>' . str_repeat('<z>text</z>', 20) . '</r>');
    if ($told) $d->registerNodeClass('Dom\Element', 'El');
    return $d;
}
$d = doc(); $r = $d->documentElement;
foreach (['children', 'classList'] as $p) {
    $w = WeakReference::create($r->$p); echo $p, $w->get() ? ' alive' : ' gone', "\n";
    $id = spl_object_id($r->$p); $o = new stdClass; var_dump($r->$p === $r->$p, spl_object_id($r->$p) === $id);
    $c = clone $r; var_dump($c->$p === $r->$p, $c->$p->length === $r->$p->length); $c = null; echo "\n";
}
$w = WeakReference::create($r->children->item(0)); echo 'its item', $w->get() ? ' alive' : ' gone', "\n";
echo 'element: '; $r = null; echo 'collected: ', gc_collect_cycles(), "\n";
$r = $d->documentElement; $l = $r->classList; echo 'element: '; $r = null; $l->add('c'); echo $l->length, ' ', $l->value, "\n";
$r = $d->documentElement; $l = $r->children; echo 'element: '; $r = null; echo gc_collect_cycles(), ' ', $l->length, "\n"; $l = null; echo 'list: ', gc_collect_cycles(), "\n";
$r = $d->documentElement; isset($r->children); $w = WeakReference::create($r); $r = null; echo 'after isset(): ', gc_collect_cycles(), $w->get() ? ' alive' : ' gone', "\n";
// (A document each time: what is left would be its element.)
foreach (['children', 'classList'] as $p) {
    for ($i = 0; $i < 600; $i++) {
        if ($i === 300) { gc_collect_cycles(); $m = memory_get_usage(); }
        $e = doc(false)->documentElement->$p->length;
    }
    gc_collect_cycles(); echo $p, memory_get_usage() - $m < 20000 ? ' freed' : ' left', "\n";
}
$d = null; echo "end\n";
