<?php // A file that is no database: opening it works, the first query fails.
require __DIR__ . '/ask.php';
file_put_contents("$argv[1]/a.db", str_repeat('not a database ', 100));
file_put_contents("$argv[1]/b.db", 'short');
foreach (['a', 'b'] as $f) {
    try { $d = new PDO("sqlite:$argv[1]/$f.db"); echo "open\n"; $d->query('select * from sqlite_master'); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
    try { $d = new SQLite3("$argv[1]/$f.db"); echo "open\n"; var_dump(@$d->query('select * from sqlite_master'), $d->lastErrorCode(), $d->lastErrorMsg()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
