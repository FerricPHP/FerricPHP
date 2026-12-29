<?php // When an empty file gets its first page, and what VACUUM INTO writes into that of a copy.
require __DIR__ . '/ask.php';
chdir($argv[1]);
$size = function (string $f): string { clearstatcache(); return is_file($f) ? filesize($f) . ' ' . bin2hex((string) file_get_contents($f, false, null, 18, 2)) : 'none'; };
foreach ([
    ['begin immediate', 'commit'], ['begin exclusive', 'end'], ['begin immediate', 'rollback'], ['begin', 'commit'],
    ['begin', 'select count(*) from sqlite_master', 'commit'], ['begin immediate', 'pragma user_version = 7', 'commit', 'pragma user_version'],
    ['savepoint a', 'release a'], ['pragma journal_mode = wal', 'begin immediate', 'commit', 'pragma journal_mode = delete'],
    ['pragma query_only = 1', 'pragma journal_mode = wal', 'pragma journal_mode', 'pragma query_only', 'create table t(a)', 'pragma journal_mode = delete', 'pragma journal_mode'],
    ['pragma query_only = 1', 'begin immediate', 'commit'],
    ["attach 'o.db' as o", 'begin immediate', 'commit'],
] as $i => $all) {
    touch("$i.db");
    $d = new PDO("sqlite:$i.db");
    ask($d, ...$all);
    echo "  file: ", $size("$i.db"), "\n";
    $d = null;
    echo "  closed: ", $size("$i.db"), "\n";
}
echo 'attached: ', $size('o.db'), "\n";
foreach (['delete', 'wal'] as $mode) {
    $d = new PDO("sqlite:$mode.db");
    ask($d, "pragma journal_mode = $mode", 'create table t(a)', 'insert into t values(1)', "vacuum into '$mode-copy.db'");
    echo '  copy: ', $size("$mode-copy.db"), ' ', implode(' ', glob("$mode-copy*")), "\n";
    ask(new PDO("sqlite:$mode-copy.db"), 'pragma journal_mode', 'select * from t');
}
