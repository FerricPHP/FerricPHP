<?php
$r = [];
try { $r[] = $o->secret; } catch (Error $e) { $r[] = $e->getMessage(); }
try { $r[] = $o->tell(); } catch (Error $e) { $r[] = $e->getMessage(); }
return implode('/', $r);
