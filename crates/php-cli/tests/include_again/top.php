<?php
// A static variable of the file's own code: every include starts it again.
static $top = 0;
$top++;
if (!function_exists('top_counted')) {
    function top_counted() { static $n = 0; return ++$n; }
}
return $top * 100 + top_counted();
