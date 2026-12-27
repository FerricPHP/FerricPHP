<?php
// Run from several class scopes in one request: every site answers for
// the scope of this run.
$r = [];
try { $r[] = $o->prot; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o->priv; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o->pm(); } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o->vm(); } catch (Error $e) { $r[] = $e->getMessage(); }
try { $o->prot = $o->pub + 1; $r[] = 'set'; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = isset($o->priv) ? 'isset' : 'not set'; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o::sm(); } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o::$sp; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o::C; } catch (Error $e) { $r[] = $e->getMessage(); }
if (isset($again)) {
    // The same file run from another scope while this run is under way:
    // this run's sites answer for this run's scope afterwards.
    $inner = $again->run($o);
    try { $r[] = 'after: ' . $o->prot; } catch (Error $e) { $r[] = 'after: ' . $e->getMessage(); }
    try { $r[] = 'after: ' . $o->pm(); } catch (Error $e) { $r[] = 'after: ' . $e->getMessage(); }
    $r[] = "inner: $inner";
}
return implode(' | ', $r);
