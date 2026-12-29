<?php
// A file that is longer than its header says, as SQLite leaves it when it dies
// between the end of a VACUUM and the cut: the rest is not part of the database.
// SQLite leaves it there until the database grows or shrinks, we cut it off sooner.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['pragma journal_mode = wal', 'pragma journal_mode = delete', 'insert into t values(zeroblob(9000))', 'vacuum'] as $i => $sql) {
    $d = new PDO("sqlite:$i.db");
    $d->exec('pragma page_size = 1024; create table t(v); insert into t values(zeroblob(3000))');
    $d = null;
    file_put_contents("$i.db", str_repeat("\xaa", 4096), FILE_APPEND);
    $d = new PDO("sqlite:$i.db");
    ask($d, 'pragma page_count', $sql, 'pragma page_count', 'pragma integrity_check', 'insert into t values(1)', 'pragma page_count');
    $d = null;
    ask(new PDO("sqlite:$i.db"), 'select length(v) from t', 'pragma integrity_check');
    clearstatcache();
    if ($i > 1) echo filesize("$i.db"), "\n";
}
