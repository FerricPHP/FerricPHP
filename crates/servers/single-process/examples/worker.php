<?php
// A worker script for `php-server --worker worker.php`: it runs once per
// PHP thread, boots what the application needs (here, a counter and the
// time it booted), then handles one request after another.
//
// Set error handlers, the timezone, locale, putenv() and ini_set() up here: what a
// request changes of them is undone at its end.

$booted = microtime(true);
$count = 0;

$handler = static function () use (&$count, $booted): void {
    $count++;
    header('Content-Type: text/plain');
    echo "request #$count on this worker, booted ", round(microtime(true) - $booted, 3), " s ago\n";
    echo 'URI: ', $_SERVER['REQUEST_URI'], "\n";
    echo 'GET: ', json_encode($_GET), "\n";
};

while (php_server_handle_request($handler)) {
    // Between requests: what the request left behind.
    gc_collect_cycles();
}
