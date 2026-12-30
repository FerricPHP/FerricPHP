<?php
// SimpleXML: elements that outlive the ones their namespaces are declared on
// keep the namespaces and are written without the declarations; unset() of
// an element of a missing name makes the element first.
$r = simplexml_load_string('<r xmlns:p="urn:p" xmlns="urn:d"><c xmlns:q="urn:q"><p:b p:x="1"><q:a q:y="2">1</q:a></p:b></c></r>');
$c = $r->c[0]; $b = $c->children('urn:p')->b[0]; $a = $b->children('urn:q')->a[0]; $at = $a->attributes('urn:q')->y;
echo $a->asXML(), $b->asXML(), "\n"; unset($r->c[0]); echo $c->asXML(), "\n"; $c = null; gc_collect_cycles(); echo $a->asXML(), $b->asXML(), "\n";
$b = null; echo $a->asXML(), "\n"; print_r($a->getNamespaces(true)); print_r($a->getDocNamespaces(true)); $a->addChild('n', 'v'); $a->addChild('q:m', 'v'); echo $a->asXML(); $a = null; echo $at->asXML(), $at->getName(); print_r($at->getNamespaces()); echo $r->asXML();
$r = simplexml_load_string('<r xmlns:p="urn:p"><p:a>1</p:a><p:b/></r>');
$a = $r->children('p', true)->a[0]; $r[0] = 'x'; $r = null; echo $a->asXML(), json_encode($a->getNamespaces()), "\n";
$d = dom_import_simplexml($a); echo $d->ownerDocument->saveXML($d), $d->namespaceURI, "\n"; $d->appendChild($d->ownerDocument->createElementNS('urn:p', 'p:z')); echo $a->asXML(), "\n";
$r = simplexml_load_string('<r><a/></r>');
unset($r->none[0]); echo $r->asXML(); unset($r->none[1]); echo $r->asXML(); unset($r->x->y); echo $r->asXML(); unset($r->x->y['z']); echo $r->asXML(); unset($r->a[0]->b); echo $r->asXML();
$n = $r->nothing; try { unset($n->a[0]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
