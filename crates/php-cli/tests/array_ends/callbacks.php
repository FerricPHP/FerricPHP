<?php
// More callbacks by name than callees are kept, twice, and names that change their meaning in between.
for ($i = 0; $i < 1500; $i++) { eval("function cb_$i(\$a) { return \$a + $i; }"); }
for ($round = 0; $round < 2; $round++) {
    $sum = 0;
    for ($i = 0; $i < 1500; $i++) { $sum += call_user_func('cb_' . $i, $round) * ($i % 7 + 1); $sum += call_user_func_array("CB_$i", [$i]); }
    echo $round, ' ', $sum, "\n";
}
try { echo call_user_func('late', 1), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
eval('function late($a) { return "late $a"; }');
echo call_user_func('late', 1), ' ', call_user_func('strrev', 'abc'), ' ', call_user_func('\cb_7', 1), "\n";
