<?php
// How many files a connection has open: a server with many of them has 1024.
chdir($argv[1]);
$open = function (string $name): string {
    $links = array_map(fn ($fd) => basename((string) @readlink($fd)), glob('/proc/self/fd/*'));
    $links = array_filter($links, fn ($link) => str_starts_with($link, $name));
    sort($links);
    return implode(' ', $links);
};
foreach (['delete', 'wal'] as $mode) {
    $db = new PDO("sqlite:$mode.db");
    echo $db->query("PRAGMA journal_mode = $mode")->fetchColumn(), "\n";
    $db->exec('CREATE TABLE t(a)');
    echo 'after a write: ', $open($mode), "\n";
    $rows = $db->query('SELECT * FROM t');
    $rows->fetchAll();
    echo 'after reading: ', $open($mode), "\n";
    $rows = $db = null;
    echo 'closed: ', $open($mode), "\n";
}
$all = [];
for ($i = 0; $i < 20; $i++) {
    $all[] = $db = new PDO('sqlite:delete.db');
    $db->query('SELECT * FROM t')->fetchAll();
}
echo 'connections to one file: ', count(explode(' ', $open('delete'))), "\n";
$all = $db = null;
echo 'closed: ', $open('delete'), "\n";
