<?php
// DOM: a fixed random walk of tree changes and reads on both families of
// classes, with nodes kept across the changes and past their documents.
// Each round ends with the document as it is; a difference shows the first
// round that goes wrong.
// Left out: nodeValue and textContent written on nodes without one, which 8.5
// refuses and master ignores; an empty nodeValue, and one with `&`, which libxml2
// reads as an entity's start: both differ between its versions.
$seed = 27;
function rnd(int $n): int { global $seed; $seed = ($seed * 1103515245 + 12345) & 0x7fffffff; return ($seed >> 8) % $n; }
function pick(array $a) { return $a[rnd(count($a))]; }
$names = ['a', 'b', 'c', 'longer_than_seven', 'n0'];
$attrs = ['x', 'id', 'longer_attribute', 'xml:lang'];
$texts = ['', '1', 'text', 'a<b&c', "\u{e9}\u{4e2d}", 'a rather longer piece of text to store', '0'];
$uris = [null, 'urn:p', 'urn:q'];
$start = ['<r><a x="1">t</a><b/><a><c>u</c><c/></a></r>',
    '<r xmlns:p="urn:p" xmlns="urn:d"><a p:x="1" x="2"/><p:a><b>1</b></p:a><p:b/><c/></r>',
    '<!DOCTYPE r [<!ENTITY e "ent"><!ATTLIST a id ID #IMPLIED>]><r>x&e;y<a id="k">&e;</a><!--c--><b><![CDATA[d]]></b><?p i?></r>'];
function describe($n): string {
    if ($n === null) return 'null';
    $s = $n->nodeType . $n->nodeName . '=' . substr((string)$n->textContent, 0, 9) . '#' . ($n->nodeType == 5 ? 0 : $n->childNodes->length);
    foreach ([$n->parentNode, $n->previousSibling, $n->nextSibling, $n->ownerDocument] as $m) $s .= $m === null ? '-' : $m->nodeType;
    return $s . ($n->isConnected ? 'c' : '');
}
/** The number of nodes below $n; not into entity references. */
function size($n): int {
    $k = 1;
    for ($c = $n->nodeType == 5 ? null : $n->firstChild; $c !== null; $c = $c->nextSibling) $k += size($c);
    return $k;
}
set_error_handler(function ($no, $msg) { echo '[', $msg, ']'; return true; });
for ($round = 0; $round < 160; $round++) {
    $xml = $start[$round % 3];
    if ($round & 1) $doc = Dom\XMLDocument::createFromString($xml);
    else { $doc = new DOMDocument; $doc->loadXML($xml); }
    $held = [$doc->documentElement, $doc->documentElement->firstChild];
    for ($step = 0; $step < 40; $step++) {
        $o = pick($held); $p = pick($held); $n = pick($names); $i = rnd(4); $at = pick($attrs); $v = pick($texts); $got = null;
        $op = rnd(34);
        echo $op, ' ';
        try {
            switch ($op) {
                case 0: $got = $doc->createElement($n); break;
                case 1: $got = $doc->createTextNode($v); break;
                case 2: $got = $doc->createElementNS($uri = pick($uris), $uri ? "q:$n" : $n); break;
                case 3: case 4: case 5: $got = $o->appendChild($p); break;
                case 6: case 7: $got = $o->insertBefore($p, $o->childNodes->item($i)); break;
                case 8: $got = $o->insertBefore($p, pick($held)); break;
                case 9: if ($o->parentNode) $got = $o->parentNode->removeChild($o); break;
                case 10: $got = $o->removeChild($p); break;
                case 11: $got = $o->replaceChild($p, $o->firstChild ?? $p); break;
                case 12: $got = $o->cloneNode((bool)($i & 1)); break;
                case 13: echo $o instanceof DOMElement || $o instanceof Dom\Element ? var_export($o->getAttribute($at), true) : '-'; break;
                case 14: if ($o->nodeType == 1) $o->setAttribute($at, $v); break;
                case 15: if ($o->nodeType == 1) $o->removeAttribute($at); break;
                case 16: if ($o->nodeType == 1) echo $o->hasAttribute($at) ? 1 : 0, $o->hasAttributes() ? 1 : 0, $o->hasChildNodes() ? 1 : 0; break;
                case 17: if ($o->nodeType == 1) $o->setAttributeNS('urn:q', 'q:' . $n, $v); break;
                case 18: if ($o->nodeType == 3 || ($o instanceof DOMNode && $o->nodeType != 5)) $o->nodeValue = strtr($v, '&', '+') ?: ' '; break;
                case 19: if ($o->nodeType != 5) $o->textContent = $v; break;
                case 20: foreach ($o->childNodes as $c) echo $c->nodeName, ','; break;
                case 21: $l = $doc->getElementsByTagName($n); echo $l->length, $l->item($i)?->nodeName; $got = $l->item(0); break;
                case 22: if ($o->nodeType != 5) $got = $o->firstChild; break;
                case 23: if ($o->nodeType != 5) $got = $o->lastChild; break;
                case 24: $got = $o->nextSibling; break;
                case 25: $got = $o->parentNode; if ($got && $got->nodeType != 1) $got = null; break;
                case 26: $got = $doc->getElementById(pick($texts) ?: 'k'); break;
                case 27: if ($o->nodeType == 1) { foreach ($o->attributes as $c) echo $c->nodeName, '=', $c->value, ','; } break;
                case 28: $o->normalize(); break;
                case 29: $f = $doc->createDocumentFragment(); $f->appendChild($doc->createElement($n)); $f->appendChild($doc->createTextNode($v)); $o->appendChild($f); $f = null; break;
                case 30: echo $o->isSameNode($p) ? 1 : 0, $o->isEqualNode($p) ? 1 : 0, $o->contains($p) ? 1 : 0; break;
                case 31: if ($o->nodeType == 1) echo $o->childElementCount, $o->firstElementChild?->nodeName, $o->nextElementSibling?->nodeName; break;
                case 32: if (count($held) > 3) { $o = $p = null; unset($held[$i]); $held = array_values($held); } break;
                case 33: echo size($o); break;
            }
        } catch (Throwable $e) { echo get_class($e), ':', $e->getCode(), ':', $e->getMessage(); }
        if ($got === false) echo 'false';
        elseif ($got !== null) { echo describe($got); $held[count($held) < 9 ? count($held) : rnd(9)] = $got; }
        echo ';';
        $got = $c = $l = null;
    }
    echo "\n", $round, ' ', $doc->saveXML($doc->documentElement), "\n";
    foreach ($held as $h) echo describe($h), '|';
    $doc = $o = $p = null; $held = array_slice($held, 1); $h = null;
    foreach ($held as $h) echo describe($h), '|';
    echo "\n";
}
