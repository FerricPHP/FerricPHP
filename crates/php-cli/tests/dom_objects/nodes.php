<?php
// A node's object and what can be done to it: its properties are virtual, the
// object stores none of them.
function tried(string $what, callable $f) {
    try { echo $what, ': '; $r = $f(); echo is_object($r) ? get_class($r) : json_encode($r), "\n"; }
    catch (Throwable $e) { echo get_class($e), ': ', preg_replace('/(Cannot (?:indirectly )?modify).*/', '$1', $e->getMessage()), "\n"; }
}
set_error_handler(function ($n, $m) { echo "[$m] "; return true; });
$d = new DOMDocument;
$d->loadXML('<r a="1"><b>text</b><!-- c --><?pi data?><e/>tail</r>');
$r = $d->documentElement;
foreach ([$r, $r->firstChild, $r->firstChild->firstChild, $r->childNodes, $r->attributes, $r->attributes->item(0), $d->implementation] as $o) {
    echo get_class($o), ' ', count((array) $o), ' ', count(get_object_vars($o)), ' ', json_encode(array_keys(get_mangled_object_vars($o))), "\n";
    tried('each', function () use ($o) { $n = 0; foreach ($o as $k => $v) $n++; return $n; });
    tried('clone', fn () => clone $o);
    tried('serialize', fn () => serialize($o));
    tried('same', fn () => [$o == $o, $o == clone $o, $o <=> $o]);
    tried('bool', fn () => [(bool) $o, !$o, $o ? 1 : 2, $o && true]);
    tried('unset none', function () use ($o) { unset($o->none); return isset($o->none); });
    $c = new ReflectionObject($o);
    foreach ($c->getProperties() as $p) {
        if ($p->name === 'baseURI') continue;
        tried("$p->name", fn () => [$p->isInitialized($o), $p->isVirtual(), $p->isDefault(), is_object($v = $p->getValue($o)) ? get_class($v) : $v]);
        tried("unset", function () use ($o, $p) { unset($o->{$p->name}); return true; });
        tried("isset", fn () => [isset($o->{$p->name}), empty($o->{$p->name}), property_exists($o, $p->name)]);
        if (in_array($p->name, ['nodeValue', 'textContent', 'prefix', 'data', 'value'])) continue;
        tried("write", function () use ($o, $p) { $o->{$p->name} = 'x'; return true; });
        tried("raw", function () use ($o, $p) { $p->setRawValue($o, 'x'); return true; });
        tried("raw read", fn () => $p->getRawValue($o));
        tried("reference", function () use ($o, $p) { $x = &$o->{$p->name}; return true; });
        tried("add", function () use ($o, $p) { $o->{$p->name} .= 'y'; return true; });
        tried("array", function () use ($o, $p) { $o->{$p->name}[] = 'y'; return true; });
    }
}
// Text that is written.
$t = $r->firstChild->firstChild;
$t->data .= ' more'; $t->nodeValue = strtoupper($t->nodeValue); var_dump($t->data, $r->textContent, $t->length);
$swap = function () { return $this->nodeName; }; var_dump($swap->call($r));

// Properties of its own beside the virtual ones.
class Mine extends DOMElement { public $own = [1]; private ?Mine $p = null; public int $typed; function keep() { $this->p = $this; return $this; } }
$d->registerNodeClass('DOMElement', 'Mine');
$m = $d->createElement('mine');
var_dump(get_class($m), $m->own, isset($m->typed), $m->tagName);
$m->own[] = 2; $m->typed = 3; $r->appendChild($m->keep());
var_dump($r->lastChild === $m, $r->lastChild->own, get_object_vars($m)['typed'], count((array) $m));
$copy = clone $m; $copy->own = null; var_dump($m->own, $copy->typed, $copy->tagName, $copy->parentNode);
unset($m, $copy); var_dump(gc_collect_cycles() > 0, $r->lastChild->own, $d->saveXML($r->lastChild));

// Dynamic ones, cycles and weak references.
$n = $d->createTextNode('dyn');
$n->extra = ['x' => $n]; var_dump(isset($n->extra), array_keys(get_object_vars($n)) === array_keys(array_diff_key(get_object_vars($n), [])), count(get_object_vars($n)));
$w = WeakReference::create($n); $map = new WeakMap; $map[$n] = 'noted';
unset($n); var_dump($w->get() === null); gc_collect_cycles(); var_dump($w->get(), count($map));
$list = $r->getElementsByTagName('*'); $first = $list->item(0); $w = WeakReference::create($list);
unset($list); var_dump($w->get(), $first->nodeName);
$x = new DOMXPath($d); $ns = $x->query('namespace::*', $r)->item(0); var_dump(get_class($ns), $ns->nodeName, $ns->parentNode === $r);
unset($r, $d, $x); var_dump($ns->nodeValue, $ns->ownerDocument->nodeName);
$h = Dom\HTMLDocument::createFromString('<!DOCTYPE html><p class="a b">x<i>y</i></p>');
$p = $h->body->firstChild; var_dump($p->children === $p->children, $p->classList === $p->classList, $p->classList->length, $p->children->length, get_class($p->children));
$w = WeakReference::create($p->children); $q = $p; unset($p); var_dump($w->get() === $q->children); unset($q); gc_collect_cycles(); var_dump($w->get());
