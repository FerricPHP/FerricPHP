<?php
set_error_handler(function ($n, $m) { fwrite(STDOUT, preg_replace('/\{closure.*\}/', '{closure}', $m) . "\n"); return true; });
function shout() {
    ob_start(function ($b) { if (Fiber::getCurrent()) Fiber::suspend(); echo 'lost'; return "[$b]"; }, 2);
    echo "abcd";
    ob_end_clean();
    echo "\n";
}
class C { static function m() { shout(); ob_start(function ($b) { echo 'lost'; return $b; }, 2); print "abcd"; ob_end_clean(); echo "\n"; } }
shout();
C::m();
$fs = [new Fiber('shout'), new Fiber('C::m')];
foreach ($fs as $f) { $f->start(); while ($f->isSuspended()) $f->resume(); }
ob_start(function ($b) { echo 'lost'; return $b; }, 2);
echo "main";
ob_end_clean();
echo "\n";
