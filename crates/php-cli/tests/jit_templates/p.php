<?php
// Dynamic properties fetched for writing.
#[AllowDynamicProperties] class G { function __get($n) { echo "__get($n)\n"; return [9]; } }
#[AllowDynamicProperties] class S { function __set($n, $v) { echo "__set($n)\n"; $this->$n = $v; } }
#[AllowDynamicProperties] class P { public $decl = [1]; private $priv = [2]; function privPush($v) { $this->priv[] = $v; $this->dyn[] = $v; return $this; } }
class Q extends P { function childPush($v) { $this->priv[] = $v; return $this; } }
function addProps($o, $n) { for ($i = 0; $i < $n; $i++) { $o->{"extra$i"} = $i; } return 0; }
function byref(&$a) { $a[] = 'r'; }
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
for ($n = 0; $n < 3; $n++) {
    $o = new stdClass; $o->list = [1, 2]; $o->n = 1; $o->s = 'ab'; $o->nested = ['a' => ['b' => 1]];
    $o->list[] = 3; $o->list[0] += 10; $o->list[1]++; $o->nested['a']['c'] = 2; $o->nested['z'][] = 1;
    array_pop($o->list); sort($o->list); byref($o->list); array_push($o->list, 7, 8);
    $o->n += 5; $o->n++; $o->s .= 'cd'; $o->s[0] = 'X';
    debug_zval_dump($o);
    $c = clone $o; $c->list[] = 'clone'; $c->nested['a']['b'] = 'changed'; array_shift($c->list);
    var_dump(count($o->list), count($c->list), $o->nested['a']['b'], $c->nested['a']['b']);
    $r = &$o->list; $r[] = 'via ref'; unset($r); var_dump(end($o->list));
    foreach ($o->list as &$v) { if (is_int($v)) { $v *= 2; } } unset($v); var_dump($o->list);
    $o->list[addProps($o, 40)] = 'after growth'; var_dump($o->list[0], count((array)$o));
    $o->missing[] = 1; $o->missing2['k']['j'] = 2; var_dump($o->missing, $o->missing2);
    unset($o->list); show(function () use ($o) { $o->list[] = 'recreated'; return $o->list; });
    $j = json_decode('{"items":[1,2],"meta":{"tags":["a"]}}'); $j->items[] = 3; $j->meta->tags[] = 'b'; array_pop($j->items);
    echo json_encode($j), "\n";
    $g = new G; show(function () use ($g) { $g->a[] = 1; return isset($g->a); });
    $g->real = [1]; $g->real[] = 2; show(fn() => $g->real);
    $s = new S; $s->arr = [1]; $s->arr[] = 2; show(fn() => $s->arr);
    $p = new Q; $p->privPush('x')->privPush('y'); show(fn() => $p->childPush('child'));
    debug_zval_dump($p);
    $arr = [new stdClass]; $arr[0]->l = []; $arr[0]->l[] = 1; $arr[0]->l[] = 2; show(fn() => $arr[0]->l);
    $name = 'dynname'; $o->$name = []; $o->$name[] = 1; $o->{'dyn' . 'name'}[] = 2; show(fn() => $o->dynname);
    $t = null; show(function () use ($t) { $t->x[] = 1; });
    $i = 5; show(function () use ($i) { $i->x[] = 1; });
}
