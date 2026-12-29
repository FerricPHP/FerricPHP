<?php // process.php FILE TIMEOUT STEP...: another process. A step is a statement, "wait MS", "ready FILE" (makes that file) or "until FILE" (waits until it is there).
require __DIR__ . '/ask.php';
try {
    $d = new PDO("sqlite:$argv[1]", null, null, [PDO::ATTR_TIMEOUT => (int) $argv[2]]);
} catch (PDOException $e) {
    exit($e->getMessage());
}
foreach (array_slice($argv, 3) as $step) match (true) {
    str_starts_with($step, 'wait ') => usleep(1000 * (int) substr($step, 5)),
    str_starts_with($step, 'ready ') => touch(substr($step, 6)),
    str_starts_with($step, 'until ') => (function (string $file) {
        for ($i = 0; $i < 1000 && !file_exists($file); $i++) { usleep(10000); clearstatcache(); }
    })(substr($step, 6)),
    default => ask($d, $step),
};
