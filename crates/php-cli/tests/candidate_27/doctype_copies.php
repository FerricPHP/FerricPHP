<?php
// Copies of a document type: XMLReader::expand() makes none, importNode()
// and cloneNode() one with its declarations, which are freed once.
$xml = '<!DOCTYPE a [<!ENTITY e "x"><!ENTITY f "<b/>"><!ENTITY % p "q"><!ELEMENT a ANY><!ATTLIST a k CDATA "d"><!--c--><!NOTATION n SYSTEM "s">]><a>&e;</a>';
$r = XMLReader::XML($xml);
while ($r->read()) { $x = $r->expand(); echo $r->nodeType, ' ', $x ? get_class($x) : 'none', "\n"; unset($x); }
$r->close();
$d = new DOMDocument; $d->loadXML($xml);
foreach ([true, false] as $deep) {
  $c = $d->doctype->cloneNode($deep); echo $c->name, ' ', count($c->entities), "\n";
  $e = $c->entities->getNamedItem('e'); unset($c); echo $e->nodeName, "\n"; unset($e);
  $c = $d->doctype->cloneNode($deep); unset($c);
}
$i = new DOMDocument; $t = $i->importNode($d->doctype, true); echo get_class($t), ' ', $t->entities->length, "\n";
$f = $t->entities->getNamedItem('f'); unset($t); echo $f->nodeName, "\n"; unset($f);
$t = $i->importNode($d->doctype); unset($i); echo $t->name, "\n"; unset($t);
$i = new DOMDocument; $t = $i->importNode($d->doctype); $i->appendChild($t); echo $i->saveXML(); unset($t); $e = $i->doctype->entities->getNamedItem('e'); $i->removeChild($i->doctype); echo $e->nodeName, "\n"; unset($i, $e);
$c = clone $d; $x = $c->doctype; $c->removeChild($x); unset($c); echo $x->entities->length, "\n"; unset($x);
echo "done\n";
