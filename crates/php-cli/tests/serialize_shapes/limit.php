<?php
// A text whose value fits, and one whose value does not: the usual fatal
// error, after the objects made so far.
function text($n) { $t = "a:$n:{"; for ($i = 0; $i < $n; $i++) { $t .= "i:$i;a:1:{i:0;O:8:\"stdClass\":0:{}}"; } return $t . '}'; }
echo count(unserialize(text(1000))), "\n";
$big = text(100000);
register_shutdown_function(function () { echo preg_replace('/\d+/', 'N', error_get_last()['message'] ?? 'no error'), "\n"; });
ini_set('display_errors', '0');
unserialize($big);
echo "not reached\n";
