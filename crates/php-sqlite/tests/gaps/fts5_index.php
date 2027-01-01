<?php // The index of an FTS5 table as SQLite writes it, page by page: the tables behind it have the same bytes
[, $dir] = $argv;
function dump(SQLite3 $d, string $what, string $v = 'v'): void {
    $out = [];
    foreach (['data' => 'id, hex(block)', 'idx' => 'segid, hex(term), pgno', 'content' => '*', 'docsize' => 'id, hex(sz)', 'config' => 'k, v'] as $of => $columns) {
        $r = @$d->query("SELECT $columns FROM {$v}_$of");
        if (!$r) { $out[] = "$of: none"; continue; }
        $all = '';
        for ($n = 0; $row = $r->fetchArray(SQLITE3_NUM); $n++) $all .= json_encode($row, JSON_INVALID_UTF8_SUBSTITUTE) . "\n";
        $out[] = strlen($all) < 400 ? "$of: " . str_replace("\n", ' ', $all) : "$of: $n " . md5($all);
    }
    echo "$what\n  ", implode("\n  ", $out), "\n";
}
// The words that a table has, whatever pages they are on.
function words(SQLite3 $d, string $what): void {
    echo "$what: ", @$d->exec("INSERT INTO v(v) VALUES('integrity-check')") ? 'sound' : $d->lastErrorMsg(), ' ', $d->querySingle('SELECT count(*) FROM v'), "\n";
}
$tables = ['a', 'a, b', "a, b UNINDEXED, prefix='1 3'", 'a, tokenize=porter', "a, tokenize='porter ascii'", 'a, tokenize="unicode61 remove_diacritics 0 tokenchars \'-_\'"', "a, tokenize='unicode61 remove_diacritics 2 categories ''L* N* P*'''", 'a, tokenize=trigram', "a, tokenize='trigram case_sensitive 1'", 'a, columnsize=0'];
$texts = ['', 'hello', 'Hello world, hello', 'Élan vital - ÉLAN über Straße ΑΣ ας', 'x_y-z 12.5 3rd', 'Юникод и ещё Слова СЛОВА', '漢字 かな カナ', "a\u{301}b e\u{308} \u{1F600} \u{10400}", 'running ponies caresses relational conditional rationally hopping falling agreed plastered motoring', 'generalizations oscillators controlling happily skies ties yy by a an the ied sses ies'];
foreach ($tables as $i => $columns) {
    $d = new SQLite3(':memory:');
    echo "== $columns: ", var_export($d->exec("CREATE VIRTUAL TABLE v USING fts5($columns)"), true), "\n";
    if ($i == 0) { $r = $d->query('SELECT type, name, tbl_name, sql FROM sqlite_master'); while ($row = $r->fetchArray(SQLITE3_NUM)) echo implode(' | ', array_map(fn($x) => $x ?? 'NULL', $row)), "\n"; }
    dump($d, 'empty');
    $d->exec('BEGIN');
    $s = $d->prepare('INSERT INTO v(a) VALUES(?)');
    foreach ($texts as $text) { $s->bindValue(1, $text); $s->execute(); $s->reset(); }
    $d->exec('COMMIT');
    dump($d, 'rows');
    $d->exec("UPDATE v SET a = 'hello again' WHERE rowid = 2");
    dump($d, 'update');
    $d->exec('DELETE FROM v WHERE rowid IN (3, 5)');
    dump($d, 'delete');
    echo $d->changes(), ' ', $d->lastInsertRowID(), "\n";
    words($d, 'check');
}
// What is in a transaction, and what isn't any more.
$d = new SQLite3("$dir/v.db");
$d->exec('CREATE VIRTUAL TABLE v USING fts5(a, b)');
$d->exec("BEGIN; INSERT INTO v VALUES('one', 'x'); ROLLBACK");
dump($d, 'rolled back');
$d->exec("BEGIN; INSERT INTO v VALUES('one', 'x'), ('two', 'y'); SAVEPOINT s; INSERT INTO v VALUES('three', 'z'); DELETE FROM v WHERE a = 'one'; ROLLBACK TO s; INSERT INTO v VALUES('four', 'u'); COMMIT");
words($d, 'savepoint');
foreach (["INSERT INTO v(rowid, a) VALUES(2, 'again')", "INSERT OR REPLACE INTO v(rowid, a) VALUES(2, 'again')", "INSERT OR IGNORE INTO v(rowid, a) VALUES(2, 'never')", "INSERT INTO v(rowid, a) VALUES(7, 'seven'), (2, 'no'), (8, 'eight')", "UPDATE v SET rowid = 9 WHERE rowid = 1", "UPDATE OR REPLACE v SET rowid = 9 WHERE rowid = 2", "UPDATE v SET a = a || ' more'", "REPLACE INTO v(rowid, a, b) VALUES(9, NULL, 12.5), (9, x'61', 3)", "DELETE FROM v WHERE a MATCH 'more'"] as $sql) {
    echo var_export(@$d->exec($sql), true), ' ', $d->lastErrorMsg(), ' ', $d->changes(), "\n";
    words($d, $sql);
    echo var_export(@$d->exec("BEGIN; INSERT INTO v VALUES('before', 1); $sql"), true), ' ';
    $d->exec('COMMIT');
    words($d, 'in a transaction');
}
$d->exec('CREATE TABLE t(x); CREATE TRIGGER i AFTER INSERT ON t BEGIN INSERT INTO v(a, b) VALUES(new.x, new.rowid); END; CREATE TRIGGER o AFTER DELETE ON t BEGIN DELETE FROM v WHERE b = old.rowid; END');
$d->exec("INSERT INTO t VALUES('by a trigger'), ('and another')"); words($d, 'trigger');
$d->exec("DELETE FROM t WHERE x LIKE 'by%'"); words($d, 'trigger');
echo $d->querySingle("SELECT group_concat(a) FROM v WHERE v MATCH 'another'"), "\n";
// Many segments, which are merged, and long lists of rows.
foreach (['', "INSERT INTO v(v, rank) VALUES('pgsz', 64)", "INSERT INTO v(v, rank) VALUES('automerge', 0)", "INSERT INTO v(v, rank) VALUES('crisismerge', 3)"] as $option) {
    $d = new SQLite3(':memory:');
    $d->exec("CREATE VIRTUAL TABLE v USING fts5(a); $option");
    for ($i = 1; $i <= 15; $i++) $d->exec("INSERT INTO v VALUES('the row $i of " . str_repeat("word$i ", $i) . "')");
    dump($d, "15 rows, $option");
    $d->exec("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) INSERT INTO v SELECT 'the ' || i || ' of ' || (i * 7919 % 1009) || ' ' || substr('abcdefghijklmnop', i % 16) FROM n");
    words($d, 'many');
    for ($i = 1; $i <= 40; $i++) $d->exec("DELETE FROM v WHERE rowid = $i * 50; INSERT INTO v VALUES('once more $i')");
    words($d, 'more');
    echo var_export($d->exec("INSERT INTO v(v) VALUES('optimize')"), true), ' ', $d->changes(), ' ', $d->lastInsertRowID(), "\n";
    words($d, 'optimized');
    echo strlen($d->querySingle('SELECT block FROM v_data WHERE id = 10')) > 0 ? '' : 'no structure', $d->querySingle('SELECT count(DISTINCT segid) FROM v_idx'), " segment\n";
    $d->exec("INSERT INTO v(v) VALUES('rebuild')");
    dump($d, 'rebuilt');
    $d->exec('DELETE FROM v');
    words($d, 'no rows');
}
foreach (["'nix'", "'merge', 10", "'merge', -1", "'pgsz', 10", "'pgsz', 100", "'usermerge', 1", "'hashsize', 5000", "'rank', 'bm25(10.0)'", "'delete-all'"] as $command) {
    $d = new SQLite3(':memory:');
    $d->exec("CREATE VIRTUAL TABLE v USING fts5(a); INSERT INTO v VALUES('x')");
    echo $command, ': ', var_export(@$d->exec('INSERT INTO v(v' . (str_contains($command, ',') ? ', rank' : '') . ") VALUES($command)"), true), ' ', $d->lastErrorMsg(), "\n";
    dump($d, $command);
}
// Damage is seen.
foreach (["UPDATE v_content SET c0 = 'other'", 'DELETE FROM v_docsize', "UPDATE v_data SET block = x'0102' WHERE id = 1", "UPDATE v_data SET block = x'00000006046f6e65' WHERE id > 100", 'DELETE FROM v_data WHERE id > 100'] as $damage) {
    $d = new SQLite3("$dir/d.db");
    $d->exec("CREATE VIRTUAL TABLE v USING fts5(a); INSERT INTO v VALUES('one two')"); $d->close();
    $d = new SQLite3("$dir/d.db");
    $d->exec($damage); $d->close();
    $d = new SQLite3("$dir/d.db");
    words($d, $damage); $d->close(); unlink("$dir/d.db");
}
