<?php
// DOM: the methods and property reads that have a direct way, and what a
// program can see of it: arguments of other types, by reference, by name,
// too few and too many; errors and warnings; subclasses; the identity, the
// lifetime and the reference counts of nodes; reads through every operator.
// Left out: writes to read-only properties (master declares them
// private(set), with another message).
function show(string $t, $v): void { echo $t, ': '; var_dump(is_object($v) ? get_class($v) : $v); }
function attempt(string $t, callable $f): void {
    try { $v = $f(); echo $t, ': '; var_dump(is_object($v) ? get_class($v) . ' ' . ($v->nodeName ?? '') : $v); }
    catch (Throwable $e) { echo $t, ': ', get_class($e), '(', $e->getCode(), ') ', $e->getMessage(), "\n"; }
}
class Str { public function __construct(private string $s) {} public function __toString(): string { echo '{', $this->s, '}'; return $this->s; } }
$xml = '<!DOCTYPE r [<!ENTITY e "ent"><!ATTLIST x id ID #IMPLIED>]><r xmlns:p="urn:p" a="1" p:b="2" empty=""><x id="i1">one</x><p:y p:z="q">two<!--c--></p:y><![CDATA[cd]]>&e;<?pi data?><x id="i2" longer_than_seven="a longer value &amp; more"/> </r>';
$d = new DOMDocument; $d->loadXML($xml); $r = $d->documentElement;
echo "-- attributes\n";
$i = 'a'; $ref = &$i;
foreach (['a', 'p:b', 'b', 'empty', 'none', '', "a\0b", 'xmlns:p', 'xmlns'] as $n) {
    echo json_encode($n), ' '; attempt('get', fn() => $r->getAttribute($n)); attempt('has', fn() => $r->hasAttribute($n));
}
attempt('by reference', fn() => $r->getAttribute($ref));
attempt('by name', fn() => $r->getAttribute(qualifiedName: 'a'));
attempt('object', fn() => $r->getAttribute(new Str('a')));
attempt('int', fn() => $r->getAttribute(1));
attempt('null', fn() => $r->getAttribute(null));
attempt('array', fn() => $r->getAttribute([]));
attempt('none', fn() => $r->getAttribute());
attempt('many', fn() => $r->getAttribute('a', 'b'));
attempt('set', fn() => $r->setAttribute('a', '3'));
attempt('set new', fn() => $r->setAttribute('n', 'v<&"'));
attempt('set number', fn() => $r->setAttribute('num', 12.5));
attempt('set null', fn() => $r->setAttribute('nul', null));
attempt('set object', fn() => $r->setAttribute(new Str('o'), new Str('p')));
attempt('set invalid', fn() => $r->setAttribute('1 2', 'x'));
attempt('set empty', fn() => $r->setAttribute('', 'x'));
attempt('set xmlns', fn() => $r->setAttribute('xmlns:q', 'urn:q'));
attempt('set ns', fn() => $r->setAttributeNS('urn:q', 'q:k', '1'));
attempt('set ns null', fn() => $r->setAttributeNS(null, 'k', '2'));
attempt('set ns bad', fn() => $r->setAttributeNS(null, 'k:l', '2'));
attempt('set ns int', fn() => $r->setAttributeNS('urn:q', 'q:k', 5));
attempt('remove', fn() => $r->removeAttribute('k'));
attempt('remove none', fn() => $r->removeAttribute('k'));
attempt('remove empty', fn() => $r->removeAttribute(''));
attempt('attributes', fn() => $r->hasAttributes());
attempt('attributes extra', fn() => $r->hasAttributes(1));
echo $d->saveXML($r), "\n";
echo "-- properties\n";
function names($n) { return $n === null ? 'null' : get_class($n) . '(' . $n->nodeName . ')'; }
function tour(DOMNode $n): void {
    echo names($n), ' ', $n->nodeType, ' ', json_encode($n->nodeValue), ' ', json_encode($n->textContent), ' ', json_encode($n->localName), ' ', json_encode($n->namespaceURI), ' ', json_encode($n->prefix),
        ' <', names($n->parentNode), ' ', names($n->previousSibling), ' ', names($n->nextSibling), ' ', names($n->firstChild), ' ', names($n->lastChild), ' ', names($n->ownerDocument), ' ', names($n->parentElement), '> ', (int)$n->isConnected, $n->hasChildNodes() ? 1 : 0, $n->hasAttributes() ? 1 : 0;
    if ($n instanceof DOMElement) echo ' ', $n->tagName, ' ', names($n->firstElementChild), ' ', names($n->lastElementChild), ' ', names($n->nextElementSibling), ' ', names($n->previousElementSibling), ' ', $n->childElementCount;
    if ($n instanceof DOMCharacterData) echo ' ', $n->data, ' ', $n->length;
    if ($n instanceof DOMAttr) echo ' ', $n->name, '=', $n->value, ' ', names($n->ownerElement), ' ', (int)$n->specified;
    echo "\n";
    foreach ($n->attributes ?? [] as $a) tour($a);
    if ($n->nodeType != XML_ENTITY_REF_NODE && $n->nodeType != XML_DOCUMENT_TYPE_NODE) foreach ($n->childNodes as $c) tour($c);
}
tour($d);
var_dump(isset($r->nodeName), isset($r->nodeValue), isset($r->nothing), isset($r->parentNode->parentNode->parentNode), empty($r->firstChild), empty($r->firstChild->nextSibling->textContent), $r->nothing ?? 'default', $r?->firstChild?->nodeName);
attempt('undefined', fn() => $r->nothing);
attempt('null chain', fn() => $d->parentNode->nodeName);
attempt('unset', function () use ($r) { unset($r->nodeName); });
$name = 'nodeName'; show('variable', $r->$name); show('method result', $r->firstChild->firstChild->nodeValue);
$t = $r->firstChild; $t->nodeValue .= ' more'; $t->textContent = $t->textContent . '!'; show('compound', $t->nodeValue);
echo "-- tree\n";
$e = $d->createElement('new', 'v&amp;w'); show('created', $e);
attempt('create int', fn() => $d->createElement(5));
attempt('create invalid', fn() => $d->createElement('a b'));
attempt('create nul', fn() => $d->createElement("a\0b"));
attempt('create value object', fn() => $d->createElement('x', new Str('t'))->textContent);
attempt('create ns', fn() => $d->createElementNS('urn:n', 'n:e')->namespaceURI);
attempt('create ns null', fn() => $d->createElementNS(null, 'e')->namespaceURI);
attempt('create ns bad', fn() => $d->createElementNS('', 'n:e'));
attempt('create text', fn() => $d->createTextNode('<t>')->data);
attempt('create text int', fn() => $d->createTextNode(12)->data);
show('append', $r->appendChild($e) === $e);
attempt('append itself', fn() => $e->appendChild($e));
attempt('append parent', fn() => $e->appendChild($r));
attempt('append document', fn() => $e->appendChild($d));
attempt('append null', fn() => $e->appendChild(null));
attempt('append string', fn() => $e->appendChild('x'));
$o = new DOMDocument; $o->loadXML('<o><p/></o>');
attempt('append foreign', fn() => $r->appendChild($o->documentElement));
attempt('insert', fn() => $r->insertBefore($d->createElement('first'), $r->firstChild));
attempt('insert at end', fn() => $r->insertBefore($d->createElement('last')));
attempt('insert null', fn() => $r->insertBefore($d->createElement('last2'), null));
attempt('insert before stranger', fn() => $r->insertBefore($d->createElement('no'), $o->documentElement));
attempt('replace', fn() => $r->replaceChild($d->createElement('rep'), $r->lastChild));
attempt('replace stranger', fn() => $r->replaceChild($d->createElement('rep'), $o->documentElement));
attempt('remove', fn() => $r->removeChild($r->firstChild));
attempt('remove stranger', fn() => $r->removeChild($o->documentElement));
attempt('remove twice', function () use ($r, $d) { $x = $r->appendChild($d->createElement('z')); $r->removeChild($x); $r->removeChild($x); });
attempt('text merges', function () use ($r, $d) { $x = $r->appendChild($d->createTextNode('A')); $y = $r->appendChild($d->createTextNode('B')); return $x->data . '|' . $y->data . '|' . ($r->lastChild === $y ? 1 : 0); });
attempt('clone', fn() => $r->cloneNode()->hasChildNodes());
attempt('clone deep', fn() => $r->cloneNode(true)->childNodes->length);
attempt('clone int', fn() => $r->cloneNode(1)->childNodes->count());
attempt('fragment', function () use ($d, $r) { $f = $d->createDocumentFragment(); $f->appendChild($d->createElement('f1')); $f->appendChild($d->createElement('f2')); $l = $r->appendChild($f); return $l->nodeName . $f->childNodes->length; });
attempt('empty fragment', fn() => $r->appendChild($d->createDocumentFragment()));
attempt('second root', fn() => $d->appendChild($d->createElement('second'))->nodeName);
attempt('id', fn() => $d->getElementById('i1'));
attempt('no id', fn() => $d->getElementById('i3'));
echo $d->saveXML();
echo "-- lists\n";
$l = $d->getElementsByTagName('x');
show('list', [$l->length, $l->count(), count($l), $l->item(0)->nodeName, $l->item(9), $l->item(1) === $l[1], isset($l[1]), isset($l[2])]);
attempt('negative', fn() => $l->item(-1)); attempt('string', fn() => $l->item('1')); attempt('bad string', fn() => $l->item('x')); attempt('float', fn() => $l->item(1.5)); attempt('offset', fn() => $l['a']); attempt('write', function () use ($l) { $l[0] = 1; });
$r->appendChild($d->createElement('x')); show('live', [$l->length, $l->item(2)->nodeName]);
$r->removeChild($l->item(0)); show('live', [$l->length, $l->item(2)]);
$m = $r->attributes; show('map', [$m->length, $m->item(0)->nodeName, $m->item(50), $m->count(), $m->getNamedItem('a')->value]);
attempt('map negative', fn() => $m->item(-1));
$c = $r->childNodes; show('children', [$c->length, $c->item(0)->nodeName, $c->item(1) === $r->childNodes->item(1)]);
foreach ($d->getElementsByTagName('*') as $k => $n) echo $k, $n->nodeName, ' '; echo "\n";
foreach ($r->childNodes as $n) { if ($n->nodeName === 'f1') $r->removeChild($n); echo $n->nodeName, ' '; } echo "\n";
attempt('nul name', fn() => $d->getElementsByTagName("x\0")); attempt('by local name', fn() => $d->getElementsByTagNameNS('urn:p', 'y')->length);
echo "-- identity and lifetime\n";
show('same', [$r->firstChild === $r->firstChild, $d->documentElement === $r, $r->ownerDocument === $d, $r->firstChild->parentNode === $r]);
$id = spl_object_id($r->firstChild); $k = $r->firstChild; $k->mark = 5; show('kept', [spl_object_id($r->firstChild) === spl_object_id($k), $r->firstChild->mark]);
$k = null; show('released', isset($r->firstChild->mark));
function leaf() { $d = new DOMDocument; $d->loadXML('<a><b c="d"><e>deep</e></b></a>'); return $d->documentElement->firstChild->firstChild; }
$n = leaf(); show('leaf', [$n->nodeName, $n->textContent, $n->parentNode->getAttribute('c'), $n->ownerDocument->documentElement->nodeName]);
$n->parentNode->parentNode->removeChild($n->parentNode); show('detached', [$n->parentNode->nodeName, $n->parentNode->parentNode, $n->isConnected]);
// (The temporary handle was the last one of the detached <b>: `$n` is alone.)
$n->parentNode?->removeChild($n); show('alone', [$n->parentNode, $n->nodeName, $n->textContent]);
$a = $r->getAttributeNode('a'); $r->removeAttribute('a'); show('attribute', [$a->value, $a->ownerElement, $r->hasAttribute('a')]); $a->value = 'z'; show('attribute', $a->value);
debug_zval_dump($r->getAttribute('longer')); $s = $l->item(0)->getAttribute('longer_than_seven'); debug_zval_dump($s); $u = $s; debug_zval_dump($s);
debug_zval_dump($r->firstChild); $f = $r->firstChild; $g = $f; debug_zval_dump($f);
echo "-- subclasses\n";
class MyElement extends DOMElement {
    public $extra = 'e';
    public function getAttribute(string $n): string { return '[' . parent::getAttribute($n) . ']'; }
    public function __get($n) { return "get $n"; }
    public function __destruct() { echo '~', $this->nodeName, ' '; }
}
class MyDoc extends DOMDocument { public function createElement(string $n, string $v = '') { echo "create $n "; return parent::createElement($n, $v); } }
$d = new MyDoc; $d->registerNodeClass('DOMElement', 'MyElement'); $d->loadXML('<r a="b"><c/></r>'); $r = $d->documentElement;
show('override', [$r->getAttribute('a'), $r->hasAttribute('a'), $r->extra, $r->nothing, $r->nodeName, get_class($r->firstChild)]);
$x = $d->createElement('made', 'v'); echo get_class($x), "\n"; $r->appendChild($x); $x = null; echo "\n"; echo $d->saveXML($r), "\n"; $r = null; echo "\n";
$e = new MyElement('free', 'v', 'urn:f'); show('unowned', [$e->ownerDocument, $e->namespaceURI, $e->nodeValue]); attempt('unowned change', fn() => $e->appendChild(new DOMText('t')));
$d->appendChild($e); show('owned', $e->ownerDocument === $d); $e = null; $d = null; echo "\n";
class Raw extends DOMElement { public function __construct() {} }
$w = new Raw; attempt('no parent constructor', fn() => $w->getAttribute('a')); attempt('no parent constructor', fn() => $w->nodeName); attempt('no parent constructor', fn() => $w->appendChild($w));
echo "-- the other classes\n";
$h = Dom\XMLDocument::createFromString($xml); $r = $h->documentElement;
show('get', [$r->getAttribute('a'), $r->getAttribute('none'), $r->hasAttribute('p:b'), $r->hasAttributes(), $r->nodeName, $r->tagName, $r->nodeValue, $r->localName, $r->namespaceURI, $r->id, $r->className]);
attempt('set', fn() => $r->setAttribute('n', 'v')); attempt('set bad', fn() => $r->setAttribute('', 'v')); attempt('remove', fn() => $r->removeAttribute('n'));
attempt('set ns', fn() => $r->setAttributeNS('urn:q', 'q:k', '1')); attempt('set ns bad', fn() => $r->setAttributeNS(null, 'q:k', '1'));
attempt('create', fn() => $h->createElement('x')); attempt('create bad', fn() => $h->createElement('1')); attempt('create two', fn() => $h->createElement('x', 'y'));
attempt('append', fn() => $r->appendChild($h->createElement('x'))); attempt('append old', fn() => $r->appendChild(new DOMElement('x'))); attempt('append itself', fn() => $r->appendChild($r)); attempt('append foreign', fn() => $r->appendChild(Dom\XMLDocument::createFromString('<z/>')->documentElement)->ownerDocument === $h);
attempt('two roots', fn() => $h->appendChild($h->createElement('x'))); attempt('remove', fn() => $r->removeChild($r)); attempt('clone', fn() => $r->cloneNode(true)->childNodes->length);
attempt('tags', fn() => $h->getElementsByTagName('x')->length); attempt('id', fn() => $h->getElementById('i2')?->getAttribute('id'));
echo $h->saveXml($r), "\n";
$h = Dom\HTMLDocument::createFromString('<!DOCTYPE html><p ID=x Class="a b">t<svg viewBox="1"><linearGradient/></svg>'); $p = $h->getElementById('x');
show('html', [$p->nodeName, $p->tagName, $p->localName, $p->getAttribute('CLASS'), $p->hasAttribute('Id'), $p->lastChild->nodeName, $p->lastChild->firstChild->tagName, $p->lastChild->hasAttribute('viewbox'), $p->lastChild->hasAttribute('viewBox'), $p->className, $p->id]);
$p->setAttribute('DATA-X', '1'); $q = $h->createElement('DIV'); $p->appendChild($q); echo $h->saveHtml($p), ' ', $q->nodeName, ' ', $h->getElementsByTagName('LINEARGRADIENT')->length, $h->getElementsByTagName('DIV')->length, "\n";
