<?php
function site($o) {
    $r = [];
    try { $r[] = $o->a; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->b; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->m(); } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->p(); } catch (Error $e) { $r[] = $e->getMessage(); }
    $r[] = isset($o->a) ? 'isset' : 'unset';
    $r[] = empty($o->c) ? 'empty' : 'full';
    $r[] = $o->nothing ?? 'nothing';
    return implode(',', $r);
}
function writes($o) {
    try {
        $o->a = 'written'; $o->b .= '+'; $o->c += 2; $o->c++; --$o->c;
        $ref = &$o->a; $ref = 'by reference';
        $o->list['k'][] = 1;
        unset($o->b);
        echo 'writes: ', $o->a, ',', $o->c, ',', $o->b ?? 'gone', ',', json_encode($o->list), "\n";
    } catch (Error $e) { echo 'writes: ', $e->getMessage(), "\n"; }
}
function family($v) {
    $l = new Left; $r = new Right;
    $order = $v === 1 ? [$l, $r] : [$r, $l];
    $out = [];
    foreach ($order as $o) { $out[] = $o->run(); $out[] = $order[0]->other($o); }
    $out[] = $l->sib($r);
    try { $out[] = $l->step(); } catch (Error $e) { $out[] = $e->getMessage(); }
    try { $out[] = $r->hidden(); } catch (Error $e) { $out[] = $e->getMessage(); }
    return implode(' ', $out);
}
function scopes($v, $n) {
    // One file's code and one closure in the scopes of several classes,
    // another one first in each request.
    $file = __DIR__ . '/peek.php';
    $o = new Guarded;
    $in = [
        fn() => Guarded::in($file, $o), fn() => GuardedKid::kid($file, $o),
        fn() => Stranger::in($file, $o), function () use ($file, $o) { return require $file; },
    ];
    $peek = static function ($o) { try { return $o->secret . $o->tell() . $o->deep; } catch (Error $e) { return $e->getMessage(); } };
    $out = [];
    for ($i = 0; $i < 4; $i++) {
        $k = ($i + $n) % 4;
        $class = [Guarded::class, GuardedKid::class, Stranger::class, null][$k];
        $out[] = $in[$k]();
        $out[] = ($class ? Closure::bind($peek, null, $class) : $peek)($o);
    }
    return implode(' ', $out);
}
function builtin($v) {
    $all = [new ArrayObject([1, 2]), new Listed([1]), new ArrayIterator([1, 2, 3]), new SplObjectStorage];
    if ($v === 2) { $all = array_reverse($all); }
    $out = [];
    foreach ($all as $o) { $out[] = $o->count(); }
    $out[] = Suit::from($v === 1 ? 'u' : 'd')->label() . Suit::Any->name . Suit::tryFrom('x')?->label();
    $d = new DateTime('2026-01-0' . $v, new DateTimeZone('UTC'));
    $out[] = $d->format('D') . $d->modify('+1 day')->format('d');
    try { throw $v === 1 ? new RuntimeException('run', 3) : new ErrorException('err', 4); }
    catch (Exception $e) { $out[] = $e->getMessage() . $e->getCode() . $e->getLine(); }
    return implode(',', $out);
}
function read_only($v) {
    $o = new Ro($v, l: [1, 2]);
    $out = [$o->n, $o->t, $o->s, $o->set("set$v"), $o->with(9)];
    try { $o->n = 5; } catch (Error $e) { $out[] = $e->getMessage(); }
    try { $o->s = 'x'; } catch (Error $e) { $out[] = $e->getMessage(); }
    try { $out[] = $o->l; } catch (Error $e) { $out[] = $e->getMessage(); }
    return implode(',', $out);
}
function functions($s) {
    return [str_word_count($s), ucwords($s), implode('-', array_reverse(explode(' ', $s))), nl2br(wordwrap($s, 2, "\n", true)), levenshtein($s, 'a c')];
}
function many($v, $n) {
    // Classes that are gone with the request, more than are held after it.
    $sum = 0;
    for ($i = 0; $i < 400; $i++) {
        eval(($i + $n) % 2
            ? "class M$i { public \$one = 1; public \$two = 2; function f() { return 10; } }"
            : "class M$i { public \$pad; public \$two = 200; public \$one = 100; function g() {} function f() { return 1000; } }");
        $c = "M$i";
        $sum += pick(new $c) * ($i % 7);
    }
    return $sum;
}
function pick($o) { return $o->one * 3 + $o->two + $o->f(); }
