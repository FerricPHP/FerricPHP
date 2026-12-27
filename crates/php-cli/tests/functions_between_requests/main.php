<?php
// Each bit of v changes what the request declares, or in which order.
$v = (int) $_GET['v'];
$n = (int) $_GET['n'];
if ($v & 1) {
    require __DIR__ . '/more.php';
}
require __DIR__ . '/calls.php';
if ($v & 2) {
    require __DIR__ . '/plugged.php';
}
require __DIR__ . '/guarded.php';
if ($v & 4) {
    function sometimes($n) { return "main's $n"; }
}
if (($v & 12) === 8) {
    eval("function sometimes(\$n) { return 'evaluated in $n, ' . \$n; }");
}
if ($v & 16) {
    // Another function of the name in each such request.
    file_put_contents(__DIR__ . '/made.php', "<?php function made(\$n) { return 'made in $n, ' . \$n; }");
    if (function_exists('opcache_invalidate')) {
        opcache_invalidate(__DIR__ . '/made.php', true);
    }
    require __DIR__ . '/made.php';
}
require __DIR__ . ($v & 32 ? '/b.php' : '/a.php');
foreach ([1, 2] as $round) {
    foreach (calls($round) as $line) {
        echo $line, "\n";
    }
}
echo implode(' ', get_defined_functions()['user']), "\n";
if ($v & 64) {
    opcache_reset();
}
if ($v & 128) {
    opcache_invalidate(__DIR__ . '/a.php', true);
    opcache_invalidate(__DIR__ . '/calls.php', true);
}
