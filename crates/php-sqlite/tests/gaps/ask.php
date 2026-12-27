<?php
// What the scripts of this folder share. ask() runs statements one by one and
// prints their rows, or the error; process() runs them in another process.
function show(mixed $v): string
{
    if (is_array($v)) return '[' . implode(', ', array_map('show', $v)) . ']';
    if (is_string($v) && (!preg_match('//u', $v) || preg_match('/[\0-\x08]/', $v))) return "x'" . bin2hex($v) . "'";
    return is_float($v) ? var_export($v, true) : json_encode($v, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
}
function ask(PDO $d, string ...$statements): void
{
    foreach ($statements as $q) {
        echo strlen($q) > 200 ? substr($q, 0, 60) . '...' : $q, "\n";
        try {
            $s = $d->query($q);
            foreach ($s->fetchAll(PDO::FETCH_NUM) as $r) echo '  ', show($r), "\n";
        } catch (PDOException $e) {
            echo '  ', $e->getMessage(), "\n";
        }
        $s = null;
    }
}
function start_process(string $file, int $timeout, string ...$steps)
{
    $args = array_map('escapeshellarg', [PHP_BINARY, '-d', 'memory_limit=1G', __DIR__ . '/process.php', $file, (string) $timeout, ...$steps]);
    return popen(implode(' ', $args) . ' 2>&1', 'r');
}
function process(string $file, string ...$steps): void
{
    echo "  other process:\n", preg_replace('/^/m', '    ', trim(stream_get_contents(start_process($file, 0, ...$steps)))), "\n";
}
