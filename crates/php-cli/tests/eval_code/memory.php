<?php
// Nothing of code that declares nothing is left when it has run.
foreach (['', 'return 1;', '$q = $x + 1;', 'return strlen("abcdefghijklmnop") + $x;', 'if ($x) { $q = $x; } else { $q = 0; }', '$q = [$x, $x];'] as $c) {
    $x = 1; $left = []; $r = $q = null;
    for ($i = 0; $i < 6; $i++) { $b = memory_get_usage(); $r = eval($c); $r = $q = null; $left[] = memory_get_usage() - $b; }
    echo $c, ': ', implode(' ', $left), "\n";
}
