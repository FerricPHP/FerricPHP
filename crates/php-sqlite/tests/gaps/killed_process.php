<?php
// A process is killed while it writes to a database. The file then becomes
// another one with the same number: an empty one, or a copy put in its place.
// What the killed process knew of its log is no part of that one.
$file = $argv[1] . '/killed.db';
$copy = $argv[1] . '/copy.db';

const KILLED = <<<'PHP'
    [$_, $file, $size, $mode, $commits] = $argv;
    $db = new PDO("sqlite:$file");
    $db->exec("PRAGMA page_size=$size");
    $db->exec("PRAGMA journal_mode=$mode");
    $db->exec('CREATE TABLE old(n, s)');
    for ($i = 0; $i < $commits; $i++) {
        $db->exec("INSERT INTO old VALUES($i, '" . str_repeat('old', 900) . "')");
    }
    $db->exec('BEGIN; INSERT INTO old VALUES(1, 1)');
    posix_kill(posix_getpid(), 9);
    PHP;

function look(string $what, string $file): void {
    $db = new PDO("sqlite:$file");
    $row = $db->query('SELECT count(*), sum(n), sum(length(s)) FROM t')->fetch(PDO::FETCH_NUM);
    echo "  $what: ", json_encode($row), ' ', $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
}

foreach (['delete', 'wal'] as $mode) {
    foreach ([[1024, 4096], [4096, 1024], [4096, 4096], [512, 65536]] as [$old, $new]) {
        foreach ([0, 5] as $commits) {
            foreach (['empty', 'copy'] as $kind) {
                echo "$mode, $commits commits, $old then $new, $kind\n";
                foreach (glob($argv[1] . '/*') as $left) {
                    unlink($left);
                }
                $db = new PDO("sqlite:$copy");
                $db->exec("PRAGMA page_size=$new");
                $db->exec('CREATE TABLE t(n, s)');
                $db->exec("INSERT INTO t VALUES(1, 'copied'), (2, '" . str_repeat('copy', 700) . "')");
                $db = null;
                $options = php_ini_loaded_file() ? [] : ['-n'];
                $child = proc_open([PHP_BINARY, ...$options, '-r', KILLED, '--', $file, "$old", $mode, "$commits"], [], $pipes);
                proc_close($child);
                @unlink("$file-wal");
                @unlink("$file-shm");
                file_put_contents($file, $kind === 'empty' ? '' : file_get_contents($copy));
                try {
                    if ($kind === 'copy') {
                        look('read', $file);
                    }
                    $db = new PDO("sqlite:$file");
                    $db->exec("PRAGMA page_size=$new");
                    $db->exec('CREATE TABLE IF NOT EXISTS t(n, s)');
                    $db->exec("INSERT INTO t VALUES(10, '" . str_repeat('new', 2000) . "')");
                    $db->exec('UPDATE t SET n = n + 1');
                    $db = null;
                    look('written', $file);
                } catch (PDOException $e) {
                    echo '  ', $e->getMessage(), "\n";
                }
            }
        }
    }
}
