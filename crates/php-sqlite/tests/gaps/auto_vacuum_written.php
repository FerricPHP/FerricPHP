<?php // auto_vacuum is in the file, with a pointer map that fits it, after everything that gives pages another place
$dir = $argv[1];
$n = 0;
$number = fn(string $s, int $at) => unpack('N', $s, $at)[1];
// The setting as a new connection sees it, the header's fields, and the size.
$look = function (string $file, string $what) use ($number) {
    clearstatcache();
    $head = file_get_contents($file, false, null, 0, 100);
    $d = new SQLite3($file);
    $mode = $d->querySingle('PRAGMA auto_vacuum');
    printf("  %s: mode %d, header %s %d, %d pages, %d free, %s\n", $what, $mode, $number($head, 52) ? 'root' : 'none',
        $number($head, 64), filesize($file) / $d->querySingle('PRAGMA page_size'), $d->querySingle('PRAGMA freelist_count'),
        $d->querySingle('PRAGMA integrity_check'));
    $d->close();
};
$open = function (string $file) {
    $d = new SQLite3($file);
    $d->enableExceptions(true);
    return $d;
};

foreach (['FULL', 'INCREMENTAL', '2', 'none'] as $mode) {
    echo "$mode\n";
    $file = "$dir/" . ++$n . '.db';
    $d = $open($file);
    $d->exec("PRAGMA auto_vacuum = $mode");
    echo '  before a table: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->exec('CREATE TABLE t(a)');
    echo '  after it: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->close();
    $look($file, 'a table');

    $file = "$dir/" . ++$n . '.db';
    $d = $open($file);
    $d->exec("PRAGMA auto_vacuum = $mode; CREATE TABLE t(a)");
    $d->close();
    $look($file, 'in one call');

    $file = "$dir/" . ++$n . '.db';
    $d = $open($file);
    $d->exec("PRAGMA page_size = 512; PRAGMA auto_vacuum = $mode; BEGIN; CREATE TABLE t(a); CREATE INDEX i ON t(a); COMMIT");
    $d->close();
    $look($file, 'small pages, in a transaction');

    $file = "$dir/" . ++$n . '.db';
    $d = $open($file);
    $d->exec("CREATE TABLE t(a); INSERT INTO t VALUES(1); PRAGMA auto_vacuum = $mode");
    echo '  too late: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->exec('CREATE TABLE u(a)');
    $d->exec('VACUUM');
    echo '  after VACUUM: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->exec('INSERT INTO t VALUES(2)');
    $d->close();
    $look($file, 'with VACUUM');

    $d = $open($file);
    $d->exec('PRAGMA auto_vacuum = 1');
    echo '  then FULL: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->exec('PRAGMA auto_vacuum = 2');
    echo '  then INCREMENTAL: ', $d->querySingle('PRAGMA auto_vacuum'), "\n";
    $d->close();
    $look($file, 'changed');
}

// What changes the places of pages.
$rows = fn(int $from, int $to, int $size) => "WITH RECURSIVE n(i) AS (SELECT $from UNION ALL SELECT i + 1 FROM n WHERE i < $to) INSERT INTO %s SELECT i, CAST(zeroblob($size) AS TEXT) || i FROM n";
$steps = [
    'three tables' => 'CREATE TABLE a(k INTEGER PRIMARY KEY, v); CREATE TABLE b(k PRIMARY KEY, v) WITHOUT ROWID; CREATE TABLE c(k, v)',
    'rows' => sprintf($rows(1, 300, 100), 'a') . ';' . sprintf($rows(1, 300, 100), 'b') . ';' . sprintf($rows(1, 40, 3000), 'c'),
    'an index of long entries' => 'CREATE INDEX cv ON c(v)',
    'another table' => 'CREATE TABLE d(x UNIQUE, y UNIQUE)',
    'its rows' => sprintf($rows(1, 200, 30), 'd'),
    'updates' => "UPDATE a SET v = v || v WHERE k % 3 = 0; UPDATE b SET v = 'short' WHERE k % 2 = 0; UPDATE c SET v = v || v WHERE k < 20",
    'deleted rows' => 'DELETE FROM a WHERE k BETWEEN 50 AND 200; DELETE FROM c WHERE k % 2 = 0',
    'a dropped index' => 'DROP INDEX cv',
    'a dropped table' => 'DROP TABLE a',
    'a new table in its place' => 'CREATE TABLE e(k INTEGER PRIMARY KEY, v); ' . sprintf($rows(1, 100, 1000), 'e'),
    'dropped in a transaction' => 'BEGIN; DROP TABLE b; CREATE TABLE f(a UNIQUE); INSERT INTO f SELECT v FROM e; DROP TABLE c; COMMIT',
    'rolled back' => 'BEGIN; DROP TABLE e; CREATE TABLE g(a); INSERT INTO g SELECT zeroblob(5000) FROM d; ROLLBACK',
    'a savepoint rolled back' => 'BEGIN; DELETE FROM e WHERE k < 50; SAVEPOINT s; DROP TABLE d; CREATE INDEX ev ON e(v); ROLLBACK TO s; INSERT INTO e VALUES(1000, zeroblob(9000)); COMMIT',
    'incremental_vacuum(3)' => 'PRAGMA incremental_vacuum(3)',
    'incremental_vacuum' => 'PRAGMA incremental_vacuum',
    'altered' => 'ALTER TABLE d ADD COLUMN z DEFAULT 1; ALTER TABLE e DROP COLUMN v; ALTER TABLE f RENAME TO ff',
    'REINDEX' => 'REINDEX',
    'VACUUM' => 'VACUUM',
    'all deleted' => 'DELETE FROM d; DELETE FROM e; DELETE FROM ff',
    'all dropped' => 'DROP TABLE d; DROP TABLE e; DROP TABLE ff',
];
foreach ([512, 4096] as $size) {
    foreach (['FULL', 'INCREMENTAL'] as $mode) {
        foreach (['DELETE', 'WAL'] as $journal) {
            echo "$mode, pages of $size, $journal\n";
            $file = "$dir/" . ++$n . '.db';
            $d = $open($file);
            $d->exec("PRAGMA page_size = $size; PRAGMA auto_vacuum = $mode");
            $d->querySingle("PRAGMA journal_mode = $journal");
            foreach ($steps as $what => $sql) {
                try {
                    $d->exec($sql);
                } catch (Exception $e) {
                    echo "  $what: ", $e->getMessage(), "\n";
                }
                $sum = '';
                $tables = $d->query("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name");
                while ($t = $tables->fetchArray(SQLITE3_NUM)) {
                    $sum .= " $t[0]=" . $d->querySingle("SELECT count(*) FROM \"$t[0]\"");
                }
                $tables->finalize();
                // How many pages the rows take can differ; how many are left over can't, where it is FULL.
                echo "  $what: mode ", $d->querySingle('PRAGMA auto_vacuum'), $mode === 'FULL' ? ', free ' . $d->querySingle('PRAGMA freelist_count') : '',
                    $sum, ', ', $d->querySingle('PRAGMA integrity_check'), "\n";
            }
            $d->close();
        }
    }
}
