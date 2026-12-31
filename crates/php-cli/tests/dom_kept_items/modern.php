<?php
// As items.php, with the classes of the `Dom` namespace.
class El extends Dom\Element { public $x; function __destruct() { echo '~', $this->localName, ' '; } }
function free(string $t): void { $a = [new stdClass, new stdClass, new stdClass]; echo $t, ':'; foreach ($a as $o) echo ' ', spl_object_id($o); echo "\n"; }
function alive(string $t, ?WeakReference $w): void { echo $t, ': ', $w?->get() ? 'alive' : 'gone', "\n"; }
$d = Dom\XMLDocument::createFromString('<!DOCTYPE r [<!ENTITY e "v"><!NOTATION n SYSTEM "s">]><r a="1"><x class="k" id="i"/><y/>t<x class="k"><x/></x></r>'); $d->registerNodeClass('Dom\Element', 'El'); $r = $d->documentElement;
$lists = [
    'childNodes' => fn() => $r->childNodes, 'getElementsByTagName' => fn() => $r->getElementsByTagName('x'), 'getElementsByClassName' => fn() => $r->getElementsByClassName('k'),
    'getElementsByTagNameNS' => fn() => $r->getElementsByTagNameNS('*', 'x'), 'attributes' => fn() => $r->attributes, 'querySelectorAll' => fn() => $r->querySelectorAll('x'),
    'entities' => fn() => $d->doctype->entities, 'notations' => fn() => $d->doctype->notations,
];
foreach ($lists as $t => $f) {
    $l = $f(); $w = WeakReference::create($l->item(0)); alive("$t item", $w);
    $w = WeakReference::create($l[0]); alive("$t offset", $w);
    foreach ($l as $n) { $w = WeakReference::create($n); break; } unset($n); alive("$t foreach", $w);
    $w = null; echo 'list goes '; $l = null; free($t);
}
$l = $r->getElementsByTagName('x'); $w = WeakReference::create($l->item(1)); $l['i']; alive('named item', $w); $l->namedItem('i'); alive('namedItem()', $w); $l->length; alive('length', $w);
$r->append('t'); $l->namedItem('i'); alive('namedItem() of a changed tree', $w); $l->length; alive('length', $w); $l = null; free('list gone');
foreach ($r->childNodes as $n) { $n->nodeName; } free('foreach'); unset($n); free('unset');
foreach ($r->getElementsByTagName('x') as $n) { $n->nodeName; } free('foreach tags'); unset($n); free('unset');
echo "-- end\n";
