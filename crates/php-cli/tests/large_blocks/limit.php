<?php
// The limit is reached by large blocks as by any others.
ini_set('memory_limit', '16M');
ini_set('display_errors', '0');
register_shutdown_function(function () {
    global $s;
    echo error_get_last()['message'], "\n", count($s) > 40 ? 'many' : count($s), ' ', strlen(end($s)), "\n";
    $s = null;
    $t = str_repeat('again', 300000);
    echo strlen($t), "\n";
});
$s = [];
while (true) {
    $s[] = str_repeat('.', 300000);
}
