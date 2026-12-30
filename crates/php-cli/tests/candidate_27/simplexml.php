<?php
// SimpleXML: child and attribute access, iteration, casts, tables, writes,
// and what a program can see of the walks: names with a NUL, namespaces,
// entity references, objects that outlive their nodes and documents.
// Left out: `$r->a[0] == $r->a` (GH-12171: master differs from 8.5),
// print_r() of an object that was never constructed (a fatal error).
function show(string $t, $v): void { echo $t, ': '; var_dump($v); }
$xml = '<?xml version="1.0"?>
<!DOCTYPE r [<!ENTITY e "ent"><!ENTITY f "<z>zz</z>">]>
<r xmlns:p="urn:p" id="7" p:id="8"><a>one</a><a k="v">two</a><p:a>three</p:a><b><c>1</c><c>2.5</c></b>
<empty/><zero>0</zero><t>x&e;y</t><m>mixed<i>in</i>tail</m><!--note--><?pi data?><cd><![CDATA[a<b]]></cd><blank> </blank><u>&f;</u><longer_name_than_seven>yes</longer_name_than_seven></r>';
$r = simplexml_load_string($xml);
echo "-- reads\n";
show('a', (string)$r->a);
show('a[1]', (string)$r->a[1]);
show('a[2]', $r->a[2]);
show('a[-1]', $r->a[-1]);
show('a[k]', (string)$r->a[1]['k']);
show('missing attribute', $r->a['k']);
show('id', [(string)$r['id'], (int)$r['id'], (float)$r['id'], (bool)$r['id'], (string)$r['none']]);
show('p:id', (string)$r->attributes('p', true)['id']);
show('urn:p', (string)$r->attributes('urn:p')->id);
show('p:a', (string)$r->children('urn:p')->a);
show('p:a by prefix', (string)$r->children('p', true)->a);
show('nul', [(string)$r->{"a\0b"}, (string)$r["id\0x"], (string)$r->children("urn:p\0x")->a, count($r->children("\0urn"))]);
show('sum', $r->b->c[0] + $r->b->c[1]);
show('text', [(string)$r->t, (string)$r->m, (string)$r->cd, (string)$r->u, (string)$r->longer_name_than_seven]);
show('int', [(int)$r->zero, (bool)$r->zero, (bool)$r->empty, (bool)$r->b, (bool)$r->none, (bool)$r->blank]);
foreach (['a', 'b', 'empty', 'zero', 'none', 'blank', 't', 'u'] as $n) {
    echo $n, ' ', var_export(isset($r->$n), true), ' ', var_export(empty($r->$n), true), ' ', $r->$n->count(), ' ', $r->$n->getName(), "|\n";
}
foreach ([0, 1, 2, -1] as $i) echo $i, ' ', var_export(isset($r->a[$i]), true), ' ', var_export(empty($r->a[$i]), true), "\n";
foreach (['id', 'none', "id\0"] as $n) echo json_encode($n), ' ', var_export(isset($r[$n]), true), ' ', var_export(empty($r[$n]), true), "\n";
echo "-- iteration\n";
foreach ($r as $k => $v) echo $k, '=', trim((string)$v), ';';
echo "\n";
foreach ($r->a as $k => $v) { echo $k, '=', $v, ' '; foreach ($v->attributes() as $n => $w) echo $n, '~', $w; }
echo "\n";
foreach ($r->attributes() as $k => $v) echo $k, '=', $v, ';';
foreach ($r->attributes('urn:p') as $k => $v) echo $k, '=', $v, ';';
echo "\n", count($r), count($r->a), count($r->b->c), count($r->none), count($r->attributes()), "\n";
class It extends SimpleXMLIterator {}
$it = simplexml_load_string($xml, 'It');
$it->rewind();
var_dump($it->valid(), $it->key(), (string)$it->current(), $it->hasChildren());
$it->next(); var_dump($it->key()); $same = $it->current() === $it->current(); var_dump($same);
for ($i = 0; $i < 20; $i++) $it->next();
var_dump($it->valid(), $it->getChildren(), $it->hasChildren());
try { $it->key(); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
try { $it->current(); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
echo "-- tables\n";
print_r($r);
var_dump((array)$r->b, get_object_vars($r->a), json_encode($r), $r->a, $r->attributes());
echo "-- names\n";
var_dump($r->getNamespaces(true), $r->getDocNamespaces(true), $r->getName(), $r->a->getName(), $r->attributes()->getName());
echo "-- xpath\n";
foreach (['//a', '//c[. > 2]', '//@id', '//@*', '//text()[contains(., "x")]', '//comment()', '//processing-instruction()', '/r/none', 'p:a', '//z'] as $q) {
    echo $q, ':'; foreach ($r->xpath($q) as $h) echo ' ', $h->getName(), '=', trim((string)$h); echo "\n";
}
var_dump($r->a->xpath('.')[0] == $r->a[0], $r->xpath('//a')[1] == $r->a[1], $r->a[0] == $r->a[1]);
var_dump($r->xpath('count(//a)'), $r->attributes()->xpath('.'));
echo "-- writes\n";
$w = simplexml_load_string('<r xmlns:p="urn:p"><a>1</a><a>2</a><q x="1"/><p:n/></r>');
$w->a[1] = 'two & <three>'; $w->a[2] = 'new'; $w->q['x'] = 5; $w->q['y'] = 'z'; $w->nw = 1.5; $w->b->c->d = 'deep'; $w->a[] = 'more';
$w->q->sub[0] = true; $w->q->sub[1] = null; $w->nw = $w->a[0]; $w->nw['at'] = $w->q['x'];
$w->n1->n2['k'] = 'v'; $w->{'n3'}[0]['z'] = 'zz';
echo $w->asXML();
$w->a = 'many'; $w->a[9] = 'far'; $w->q->sub[0][3] = 'x';
try { $w->q = []; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $w->q['x'] = new stdClass; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $w->{''} = 1; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { $w[''] = 1; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { $w[] = 1; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { $w->attributes()[] = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
$w->q->attributes()[1] = 'second'; $w->q->attributes()[7] = 'none';
$w->nw .= '+'; $w->cnt = 1; $w->cnt += 4; $w->q['x'] += 2;
unset($w->a[0], $w->q['y'], $w->b, $w->none, $w->q['none'], $w->a[9], $w->q->sub);
$n = $w->addChild('p:made', 'v&amp;w', 'urn:p'); $n->addAttribute('p:t', '<"&', 'urn:p'); $n->addAttribute('t', '1');
$n->addAttribute('t', '2'); $n->addAttribute('u', '2', 'urn:u'); $n->addChild('kid')->addChild('p2:kid', null, 'urn:2');
$n->addChild('nons', 'x', ''); echo $w->asXML(), $w->q->asXML(), "\n", $n->asXML(), "\n";
var_dump($n->getName(), $n->children('urn:p')->count(), $n->attributes()->addChild('x'));
echo "-- lifetime\n";
$doc = simplexml_load_string('<r><a><b>text</b></a><a>second</a></r>');
$b = $doc->a->b[0]; $a = $doc->a[0]; $list = $doc->a;
unset($doc->a[0]);
var_dump((string)$b, $b->getName(), $a->asXML(), (string)$list, count($list));
$a->b = 'changed'; $a->addChild('c', 'more'); unset($doc); echo $a->asXML(), ' ', $b, "\n"; unset($a); echo $b, "\n";
function leaf() { return simplexml_load_string('<x><y><z k="v">deep</z></y></x>')->y->z; }
$z = leaf(); var_dump((string)$z, (string)$z['k'], $z->xpath('ancestor::*')[0]->getName());
$c = clone $z; $c['k'] = 'other'; $c[0] = 'copy'; echo $z->asXML(), $c->asXML(), "\n";
$z = simplexml_load_string('<x><y/></x>'); $y = $z->y; $z->__construct('<new><y>1</y></new>'); $y->__construct('<other><y>2</y></other>'); echo $z->asXML(), $y->getName(), ' ', count($y), "\n";
$d = simplexml_load_string('<x><y/></x>'); $e = clone $d; $e->y = 'only in the copy'; echo $d->asXML(), $e->asXML();
foreach ($d as $k => $v) { unset($d->y); echo $k, ' ', $v->asXML(), "\n"; }
echo "-- subclasses\n";
class S extends SimpleXMLElement {
    public function __toString(): string { return '<' . parent::__toString() . '>'; }
    public function count(): int { return 42; }
}
$s = simplexml_load_string('<r><a>1</a><a>2</a></r>', 'S');
var_dump((string)$s->a, $s->a . '', strlen($s->a[1]), count($s->a), $s->a->count(), (int)$s->a, "$s->a", trim($s->a), get_class($s->a[0]), get_class($s->xpath('a')[0]));
class D extends SimpleXMLElement { public function __destruct() { echo 'd(', $this->getName(), ')'; } }
$s = new D('<r><a><b/></a><c/></r>');
foreach ($s as $k => $v) { echo $k, ' '; }
echo "\n"; $v = null; echo "\n"; $x = $s->a; $x = $x->b; echo "\n"; $x = null; $s = null; echo "\n";
echo "-- reference counts\n";
$s = simplexml_load_string('<r><a>1</a></r>'); $n = 'a' . strlen('');
debug_zval_dump($s->a); $k = $s->a; debug_zval_dump($k, $s); $t = (string)$k; $u = $t; debug_zval_dump(str_repeat($k, 9));
echo "-- uninitialized\n";
class U extends SimpleXMLElement { public function __construct() {} }
$u = new U;
foreach (['getName', '__toString', 'count', 'valid', 'current', 'key', 'children', 'attributes', 'asXML', 'getChildren', 'hasChildren', 'rewind', 'getNamespaces'] as $m) {
    try { echo $m, ' '; var_dump($u->$m()); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), ' ', $e->getTrace()[0]['function'] ?? '-', "\n"; }
}
foreach ([fn() => $u->a, fn() => $u['a'], fn() => isset($u->a), fn() => (bool)$u, fn() => (int)$u, fn() => (string)$u, fn() => $u->a = 1, fn() => count($u), fn() => $u == new U, fn() => (clone $u)::class] as $i => $f) {
    try { echo $i, ' '; var_dump($f()); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
}
echo "-- recursion\n";
// (Last: the iterators' release order decides the next object ids.)
foreach (new RecursiveIteratorIterator(simplexml_load_string($xml, 'It'), RecursiveIteratorIterator::SELF_FIRST) as $k => $v) echo get_class($v), ' ', $k, ' ', trim($v), "\n";
