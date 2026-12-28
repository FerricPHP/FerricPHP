<?php // A destructor that runs as the root's frame is closed resumes the leaf (C never ends the backtrace).
class D { function __destruct() { global $b; echo $b->current(), "\n"; $b->next(); echo $b->current(), ' ', count((new Exception)->getTrace()), "\n"; } }
function r() { $d = new D; yield 1; return 'R'; }
function m($r) { $x = yield from $r; echo "$x ", count(debug_backtrace()), "\n"; yield 'm1'; echo count((new Exception)->getTrace()), "\n"; yield 'm2'; }
function l($m) { yield from $m; yield 'l'; }
$b = l(m(r())); foreach ($b as $v) echo "v $v\n";
