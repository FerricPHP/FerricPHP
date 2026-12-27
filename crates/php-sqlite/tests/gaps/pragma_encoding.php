<?php
// PRAGMA encoding: UTF-8 is accepted, and once there is a table all is ignored.
function ask(PDO $d, string ...$all): void {
    foreach ($all as $q) {
        try { echo "$q: ", json_encode($d->query($q)->fetchAll(PDO::FETCH_NUM)), "\n"; }
        catch (PDOException $e) { echo "$q: ", $e->errorInfo[1], ' ', $e->errorInfo[2], "\n"; }
    }
}
foreach (["'UTF-8'", '"UTF-8"', 'utf8', '"nosuch"'] as $e) ask(new PDO('sqlite::memory:'), "pragma encoding = $e", 'pragma encoding', 'create table t(a)', "insert into t values('é')", 'select a, length(a), hex(a) from t');
$d = new PDO('sqlite::memory:');
ask($d, 'pragma encoding("UTF-8")', 'pragma main.encoding = "UTF-8"', 'create table t(a)', "pragma encoding = 'UTF-16'", "pragma encoding = 'UTF-16le'", "pragma encoding = 'nosuch'", 'pragma encoding');
$d = new PDO('sqlite:' . $argv[1] . '/e.db');
ask($d, 'pragma encoding = "UTF-8"'); clearstatcache(); var_dump(filesize($argv[1] . '/e.db')); ask($d, 'create table t(a)', 'pragma encoding = "UTF-16be"', 'pragma encoding');
