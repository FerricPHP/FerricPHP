<?php // integrity_check and quick_check of one table, and of one that is not there.
$d = new PDO('sqlite::memory:');
$d->exec('create table "a b"(x)');
foreach (['(5)', "('a b')", '("A B")', '=missing', '(missing)', '(sqlite_master)'] as $arg) {
    foreach (['integrity_check', 'main.quick_check'] as $p) {
        try { echo "$p$arg: ", $d->query("PRAGMA $p$arg")->fetchColumn(), "\n"; } catch (PDOException $e) { echo "$p$arg: ", $e->getMessage(), "\n"; }
    }
}
