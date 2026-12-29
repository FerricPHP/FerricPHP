<?php // After how many frames the log is moved into the database file, for each connection.
$f = "$argv[1]/a.db";
$db = new PDO("sqlite:$f");
$db->query('PRAGMA journal_mode = wal')->fetchAll();
$db->exec('CREATE TABLE t(a)');
$sizes = function (PDO $db, string $n) use ($f) {
    $said = $db->query("PRAGMA wal_autocheckpoint$n")->fetchColumn();
    $db->query('PRAGMA wal_checkpoint(TRUNCATE)')->fetchAll();
    $sizes = [];
    for ($i = 0; $i < 9; $i++) {
        $db->exec("INSERT INTO t VALUES($i)");
        clearstatcache();
        $sizes[] = intdiv(filesize("$f-wal"), 4096);
    }
    echo "$n: $said, now ", $db->query('PRAGMA wal_autocheckpoint')->fetchColumn(), ', the log: ', implode(' ', $sizes), "\n";
};
foreach (['', ' = 3', ' = 1', ' = 0', ' = -5', '(4)', ''] as $n) {
    $sizes($db, $n);
}
$other = new PDO("sqlite:$f");
$sizes($other, '');
$sizes($other, ' = 2');
$sizes($db, '');
$db->exec("ATTACH '$argv[1]/b.db' AS b; PRAGMA b.journal_mode = wal; CREATE TABLE b.t(a)");
for ($i = 0; $i < 9; $i++) {
    $db->exec("INSERT INTO b.t VALUES($i)");
}
clearstatcache();
echo 'attached: ', intdiv(filesize("$argv[1]/b.db-wal"), 4096), ', ', $db->query('SELECT count(*) FROM b.t')->fetchColumn(), " rows\n";
