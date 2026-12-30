<?php
// A document copied with its declarations (names with prefixes, notations,
// unparsed entities), the owner of every node of the copy, and imports.
$x = "<!DOCTYPE p:a [<!ELEMENT p:a (b,c:d)><!ELEMENT b ANY><!ELEMENT c:d EMPTY><!ATTLIST p:a x:y CDATA 'q' y CDATA #IMPLIED><!ATTLIST zz k:m ID #IMPLIED><!NOTATION n SYSTEM 'q'><!ENTITY u SYSTEM 'k' NDATA n><!ENTITY i 'v&#38;#38;w'><!ENTITY s SYSTEM 'f.xml'><!ENTITY % pe 'z'><!ENTITY i 'dup'>]><p:a xmlns:p='u' xmlns:x='v' xmlns:c='w'><b>&i;<b/>t<b/></b><c:d/></p:a>";
ini_set("display_errors", 0); error_reporting(0);
foreach ([0, LIBXML_NOENT, LIBXML_DTDATTR] as $o) { 
$d = new DOMDocument; $d->loadXML($x, $o); $c = clone $d; unset($d); echo $c->saveXML(); var_dump($c->validate());
$es = iterator_to_array($c->doctype->entities, false); usort($es, fn($a, $b) => strcmp($a->nodeName, $b->nodeName)); foreach ($es as $n) { echo $n->nodeName, '|', $n->textContent, '|', $n->notationName, '|', $n->systemId, '|', $n->ownerDocument === $c ? 'own' : 'other', '|', $n->parentNode?->nodeName, "\n"; }
$es = iterator_to_array($c->doctype->notations, false); usort($es, fn($a, $b) => strcmp($a->nodeName, $b->nodeName)); foreach ($es as $n) echo $n->nodeName, '|', $n->systemId, '|', $n->publicId, "\n";
$w = function ($n) use (&$w, $c) { echo $n->nodeName, $n->ownerDocument === $c ? '+' : '-', ' '; foreach ($n->childNodes ?? [] as $k) $w($k); };
$w($c->documentElement); echo "\n"; 
$t = clone $c->doctype; echo $c->saveXML($t), "\n"; 
$im = (new DOMImplementation)->createDocument(null, 'r', (new DOMImplementation)->createDocumentType('r', '', 's')); $q = clone $im; unset($im); echo $q->saveXML();
$z = new DOMDocument; $z->appendChild($z->importNode($c->documentElement, true)); unset($c); echo $z->saveXML(); $c = $z; $w($z->documentElement); echo "\n";
}
