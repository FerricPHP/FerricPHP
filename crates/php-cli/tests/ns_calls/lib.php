<?php
// Global functions for main.php: one declared when its `if` runs, one at
// compile time.
if (!function_exists('Glob_Helper')) {
    function Glob_Helper(...$a) { return 'glob(' . implode(',', $a) . ')'; }
}
function top_level() { return __FUNCTION__; }
