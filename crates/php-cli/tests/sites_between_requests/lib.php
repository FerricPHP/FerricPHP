<?php
function show($o) {
    $r = [];
    try { $r[] = $o->x; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->y; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->z; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $r[] = $o->name(); } catch (Error $e) { $r[] = $e->getMessage(); }
    return implode(',', $r);
}
function ab($o) { return $o->a . $o->b . $o->bump() . $o->bump(); }
function reader($o) {
    $r = [$o->n];
    try { $o->n = 2; $r[] = 'written'; } catch (Error $e) { $r[] = $e->getMessage(); }
    try { $o->typed = '5'; $r[] = var_export($o->typed, true); } catch (TypeError $e) { $r[] = $e->getMessage(); }
    try { $o->typed = 'five'; } catch (TypeError $e) { $r[] = $e->getMessage(); }
    return implode(',', $r);
}
function changing($o) {
    $r = [];
    try { $r[] = $o->first; $r[] = $o->second; $r[] = $o->get(); } catch (Error $e) { $r[] = $e->getMessage(); }
    return implode(',', $r);
}
function run_all($v) {
    $out = [];
    $out[] = 'show: ' . show(new Shape);
    $out[] = 'show again: ' . show(new Shape);
    $out[] = 'y: ' . (new Shape)->y();
    $magic = function ($o) {
        $r = [];
        try { $r[] = $o->real; $r[] = $o->m(); } catch (Error $e) { $r[] = $e->getMessage(); }
        return implode(',', $r);
    };
    $out[] = 'magic: ' . $magic(new Magic);
    $out[] = 'mid: ' . (new Mid)->peek(new Vault) . ' / ' . (new Mid)->peek(new Vault);
    $out[] = 'vault: ' . (new Vault)->self_() . (new Root instanceof Vault ? (new Root)->self_() : '-');
    foreach ([new C1, new C2, new C1, new C2] as $o) { $out[] = 'ab: ' . ab($o); }
    $out[] = 'private beside public: ' . (new Kid)->p() . (new Kid)->kp() . (new Par)->p();
    $out[] = 'reader: ' . reader(new Reader);
    $out[] = 'changing: ' . changing(new Changing);
    $peek = function ($o) { try { return $o->secret; } catch (Error $e) { return $e->getMessage(); } };
    $out[] = 'closure: ' . $peek(new Vault)
        . ' / ' . Closure::bind($peek, null, $v == 1 ? Vault::class : Reader::class)(new Vault)
        . ' / ' . Closure::bind($peek, null, Vault::class)(new Vault);
    return implode("\n", $out) . "\n";
}
