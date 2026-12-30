<?php
// Compound assignments to SimpleXML children, missing ones too.
$s = new SimpleXMLElement('<a><b n="1"><c>1</c></b><b/></a>'); $s->b->z .= 'p'; echo $s->asXML(); $s->b->c .= 'p'; $s->b->z .= 'r'; $s->b['n'] .= '2'; $s->b['m'] .= '2'; echo $s->asXML(); $s->b->c += 3; $s->b->z ??= 'k'; $s->q ??= 'k'; @$s->b->c++; echo $s->asXML();
$d = new DOMDocument; $d->loadXML('<!DOCTYPE a [<!ELEMENT a ANY><!--c--><!ENTITY e "x">]><a/>'); echo $d->saveXML(); $c = clone $d; echo $c->saveXML(); $i = new DOMDocument; $i->appendChild($i->importNode($d->doctype)); echo $i->saveXML();
