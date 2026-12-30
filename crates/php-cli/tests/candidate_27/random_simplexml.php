<?php
// SimpleXML: a fixed random walk of reads, writes and removals over trees
// whose objects are kept across the changes. Each round ends with the
// document as it is; a difference shows the first round that goes wrong.
$seed = 27;
function rnd(int $n): int { global $seed; $seed = ($seed * 1103515245 + 12345) & 0x7fffffff; return ($seed >> 8) % $n; }
function pick(array $a) { return $a[rnd(count($a))]; }
$names = ['a', 'b', 'c', 'longer_than_seven', 'n0'];
$attrs = ['x', 'y', 'longer_attribute'];
$texts = ['', '1', 'text', 'a<b&c', "\u{e9}\u{4e2d}", 'a rather longer piece of text to store', '0'];
$start = ['<r><a x="1">t</a><b/><a><c>u</c><c/></a></r>',
    '<r xmlns:p="urn:p" xmlns="urn:d"><a p:x="1" x="2"/><p:a><b>1</b></p:a><p:b/><c/></r>',
    '<!DOCTYPE r [<!ENTITY e "ent">]><r>x&e;y<a>&e;</a><!--c--><b><![CDATA[d]]></b><?p i?></r>'];
function describe(?SimpleXMLElement $o): string {
    if ($o === null) return 'null';
    try { return $o->getName() . '=' . substr((string)$o, 0, 12) . '#' . count($o); }
    catch (Error $e) { return get_class($e) . ':' . $e->getMessage(); }
}
set_error_handler(function ($no, $msg) { echo '[', $msg, ']'; return true; });
for ($round = 0; $round < 120; $round++) {
    $doc = simplexml_load_string($start[$round % 3]);
    $held = [$doc];
    for ($step = 0; $step < 40; $step++) {
        $o = pick($held); $n = pick($names); $i = rnd(4); $at = pick($attrs); $v = pick($texts); $got = null;
        $op = rnd(24);
        echo $op, ' ';
        try {
            switch ($op) {
                case 0: $got = $o->$n; break;
                case 1: $got = $o->$n[$i]; break;
                case 2: $got = $o[$i]; break;
                case 3: echo $o[$at] ?? '-'; break;
                case 4: $o->$n = $v; break;
                case 5: $o->$n[$i] = $v; break;
                case 6: $o[$at] = $v; break;
                case 7: unset($o->$n); break;
                case 8: unset($o->$n[$i]); break;
                case 9: unset($o[$at]); break;
                case 10: $got = $o->addChild($n, $v === '' ? null : 'v', rnd(3) ? null : 'urn:q'); break;
                case 11: $o->addAttribute($at . $i, $v); break;
                case 12: foreach ($o as $k => $w) echo $k, '~', strlen($w), ','; break;
                case 13: foreach ($o->children(pick(['urn:p', 'urn:q', 'urn:d', ''])) as $k => $w) { echo $k, ','; $got = $w; } break;
                case 14: foreach ($o->attributes() as $k => $w) echo $k, '=', $w, ','; break;
                case 15: echo isset($o->$n) ? 1 : 0, isset($o->$n[$i]) ? 1 : 0, isset($o[$at]) ? 1 : 0, empty($o->$n) ? 1 : 0; break;
                case 16: $got = $o->xpath('*')[$i] ?? null; break;
                case 17: echo json_encode($o); break;
                case 18: $got = clone $o; break;
                case 19: $o->$n->b['k'] = $v; break;
                case 20: $o->{$n}[] = $v; break;
                case 21: foreach ($o as $k => $w) { if (rnd(3) == 0) unset($w[0]); else $got = $w; if (rnd(4) == 0) break; } break;
                case 22: $o[0] = $v; break;
                case 23: echo $o->$n->count(), $o->$n->getName(); break;
            }
        } catch (Error $e) { echo get_class($e), ':', $e->getMessage(); }
        if ($got !== null) { echo describe($got); $held[count($held) < 9 ? count($held) : rnd(9)] = $got; }
        echo ';';
    }
    echo "\n", $round, ' ', $doc->asXML(), "\n";
    foreach ($held as $h) echo describe($h), '|';
    $doc = $o = null; $held = array_slice($held, 1); $h = null;
    foreach ($held as $h) echo describe($h), '|';
    echo "\n";
}
