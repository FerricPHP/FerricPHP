<?php
// The reference a list keeps to the item it returned last
// (`dom_map_cache_obj`): which lists do, when they let go of it, and what a
// program sees of it: handles, weak references, destructors, reference
// counts, possible roots.
class El extends DOMElement { public $x; function __destruct() { echo '~', $this->nodeName, ' '; } }
class Holder { public $l; function __destruct() { echo '~Holder '; } }
function doc(string $xml = '<r a="1"><x/><y/>t<x><x/></x></r>') { $d = new DOMDocument; $d->registerNodeClass('DOMElement', 'El'); $d->loadXML($xml); return $d; }
function free(string $t, bool $sort = false): void { $a = [new stdClass, new stdClass, new stdClass]; $a = array_map(spl_object_id(...), $a); if ($sort) sort($a); echo $t, ': ', implode(' ', $a), "\n"; }
function alive(string $t, ?WeakReference $w): void { echo $t, ': ', $w?->get() ? 'alive' : 'gone', "\n"; }

echo "-- which lists\n";
$d = doc(); $r = $d->documentElement;
$lists = [
    'childNodes' => fn() => $r->childNodes, 'getElementsByTagName' => fn() => $r->getElementsByTagName('x'),
    'getElementsByTagNameNS' => fn() => $r->getElementsByTagNameNS('*', 'x'), 'attributes' => fn() => $r->attributes,
    'query' => fn() => (new DOMXPath($d))->query('//x'),
];
foreach ($lists as $t => $f) {
    $l = $f(); $w = WeakReference::create($l->item(0)); alive("$t item", $w);
    $w = WeakReference::create($l[0]); alive("$t offset", $w);
    foreach ($l as $n) { $w = WeakReference::create($n); break; } unset($n); alive("$t foreach", $w);
    $w = null; echo 'list goes '; $l = null; free($t);
}
echo "-- how it lets go\n";
$l = $r->childNodes; $w = WeakReference::create($l->item(0)); alive('kept', $w);
$l->item(1); alive('another item', $w); $w = WeakReference::create($l->item(1));
$l->item(99); alive('no such item', $w); $l->item(-1); alive('negative', $w); isset($l[1]); isset($l[-1]); alive('isset', $w);
$l->length; count($l); alive('length', $w); var_dump($l->item(1) === $w->get());
$r->setAttribute('b', '2'); alive('attribute set', $w); $l->length; alive('length then', $w);
$w = WeakReference::create($l->item(1)); $r->appendChild($d->createElement('z')); alive('tree changed', $w);
$l->item(99); alive('no such item then', $w); $l->length; alive('length then', $w);
$w = WeakReference::create($l->item(1)); $r->appendChild($d->createElement('z')); $l->item(0); alive('another item then', $w);
$w = WeakReference::create($l->item(1)); $r->appendChild($d->createElement('z')); $v = $l->item(1); $v = null; alive('the same item then', $w);
$w = WeakReference::create($l->item(1)); $r->appendChild($d->createElement('z')); print_r($l); alive('dumped', $w);
$w = WeakReference::create($l->item(1)); $m = $l; $l = null; alive('one of two handles', $w); $m = null; alive('list gone', $w);
echo "-- handles\n";
// (Sorted: a destructor that runs as an iterator goes ends after the iterator
// has given its handle back, in PHP before.)
free('start'); $l = $d->getElementsByTagName('x'); $l->item(0); free('item 0'); $l->item(1); free('item 1'); $l->item(0); free('item 0');
$l->item(2); $l->length; free('length'); $r->appendChild($d->createElement('x')); free('append'); $l->length; free('length'); $l->item(3); $l = null; free('list gone');
foreach ($r->childNodes as $n) { $n->nodeName; } free('foreach'); unset($n); free('unset');
foreach ($d->getElementsByTagName('x') as $n) { $n->nodeName; } free('foreach tags'); unset($n); free('unset');
$it = $d->getElementsByTagName('x')->getIterator(); free('getIterator'); $it->next(); free('next'); $it = null; free('iterator gone', true);
$it = $r->childNodes->getIterator(); $it->next(); $it->next(); free('children'); $it = null; free('iterator gone', true);
echo "-- reference counts\n";
$l = $r->childNodes; $n = $l->item(0); debug_zval_dump($n->parentNode === $r); debug_zval_dump($l->item(0)->firstChild);
class P extends DOMElement { } $e = new DOMDocument; $e->registerNodeClass('DOMElement', 'P'); $e->loadXML('<r><x/><y/></r>');
$l = $e->documentElement->childNodes; $n = $l->item(0); ob_start(); debug_zval_dump($n); preg_match_all('/refcount\((\d+)\)/', ob_get_clean(), $m); echo 'held: ', $m[1][0], "\n";
$l->item(1); ob_start(); debug_zval_dump($n); preg_match_all('/refcount\((\d+)\)/', ob_get_clean(), $m); echo 'not held: ', $m[1][0], "\n"; $l = $n = null;
echo "-- possible roots\n";
gc_collect_cycles(); $s = gc_status()['roots']; $l = $r->childNodes; $n = $l->item(0); echo gc_status()['roots'] - $s, ' '; $l->item(1); echo gc_status()['roots'] - $s, ' ';
$n = $l->item(1); $l->item(1); echo gc_status()['roots'] - $s, ' '; $l = null; echo gc_status()['roots'] - $s, "\n"; $n = null; gc_collect_cycles();
echo "-- cycles\n";
$l = $r->childNodes; $h = new Holder; $h->l = $l; $l->item(1)->x = $h; $w = WeakReference::create($h); $h = $l = null; echo gc_collect_cycles(), ' '; alive('list in its own item', $w);
$l = $w->get()?->l; $w->get()?->l->item(0); echo gc_collect_cycles(), ' '; $l = null; echo gc_collect_cycles(), ' '; alive('another item', $w);
try { clone $r->childNodes; } catch (Error $x) { echo $x->getMessage(), "\n"; }
echo "-- end\n";
