<?php
// The same compiled methods in every request; the class they belong to is
// linked to the request's `Root`, which is a `Vault` or is not.
class Mid extends Root {
    function peek($v) {
        $r = [];
        try { $r[] = $v->secret; } catch (Error $e) { $r[] = $e->getMessage(); }
        try { $r[] = $v->open(); } catch (Error $e) { $r[] = $e->getMessage(); }
        try { $v->secret = 'w'; $r[] = 'written'; } catch (Error $e) { $r[] = $e->getMessage(); }
        try { $r[] = $v->open; } catch (Error $e) { $r[] = $e->getMessage(); }
        return implode(',', $r);
    }
}
