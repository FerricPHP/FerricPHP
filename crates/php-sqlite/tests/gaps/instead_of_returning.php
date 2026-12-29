<?php // RETURNING of statements on views, through PDO and SQLite3
$base = "CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT); CREATE TABLE log(what, x, y); INSERT INTO t VALUES(1, 1, 1), (2, 2, 2); CREATE VIEW v AS SELECT id, a, b FROM t;
    CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('b', new.a, 0); SELECT raise(IGNORE) WHERE new.a = 2; INSERT INTO t(a, b) VALUES(new.a, new.b); INSERT INTO log VALUES('i', new.id, typeof(new.b)); END;";
$more = "CREATE TRIGGER u INSTEAD OF UPDATE ON v BEGIN UPDATE t SET a = new.a, b = new.b WHERE id = old.id; INSERT INTO log VALUES('u', old.b, typeof(new.b)); END;
    CREATE TRIGGER d INSTEAD OF DELETE ON v BEGIN DELETE FROM t WHERE id = old.id; INSERT INTO log VALUES('d', old.a, old.b); END;";
$statements = [
    ['INSERT INTO v(a, b) VALUES(5, 6), (2, 7), (7, 8) RETURNING id, a, b, typeof(b), a + 1, a+1 AS z'],
    ['INSERT INTO v(a, b) VALUES(5, 6) RETURNING *'],
    ['INSERT INTO v(a) VALUES(1) RETURNING v.a, rowid, (SELECT count(*) FROM t)'],
    ['INSERT INTO v(a) SELECT a + 100 FROM t RETURNING a, ? || a', 'p'],
    ['UPDATE v SET a = a + 10, b = 3 WHERE id < 3 RETURNING id, a, b, typeof(b)'],
    ['UPDATE v SET b = 3 WHERE id = 1 RETURNING ? || b, rowid', 'p'],
    ['UPDATE v AS w SET a = 1 WHERE id = 1 RETURNING w.a, *'],
    ['DELETE FROM v WHERE id < 3 RETURNING *, a || b'],
    ['DELETE FROM v WHERE id > 100 RETURNING id'],
    ['INSERT INTO v(a) VALUES(1) RETURNING nope'],
    ['INSERT INTO v VALUES(1, 2) RETURNING a'],
    ['INSERT INTO v DEFAULT VALUES RETURNING id, a'],
    ['INSERT INTO v(a) VALUES(1) RETURNING v.*'],
];
$again = "CREATE TRIGGER r INSTEAD OF INSERT ON v WHEN new.a < 9 BEGIN INSERT INTO v(a) VALUES(new.a + 1); INSERT INTO v VALUES(0, 9, 9); INSERT INTO log VALUES('r', new.a, 0); END;";
foreach (['all' => $base . $more, 'one that writes to its view' => $base . $again, 'only INSERT' => $base, 'none' => 'CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT); CREATE TABLE log(x); INSERT INTO t VALUES(1, 1, 1); CREATE VIEW v AS SELECT id, a, b FROM t'] as $which => $sql) {
    echo "triggers: $which\n";
    $pdo = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
    $pdo->exec($sql);
    $lite = new SQLite3(':memory:');
    $lite->exec($sql);
    foreach ($statements as $statement) {
        [$q, $arg] = $statement + [1 => null];
        echo "  $q => ";
        $s = $pdo->prepare($q);
        if (!$s || !$s->execute($arg === null ? null : [$arg])) {
            echo 'error ', ($s ?: $pdo)->errorInfo()[2], "\n";
            continue;
        }
        $names = array_map(fn($i) => $s->getColumnMeta($i)['name'], range(0, $s->columnCount() - 1));
        echo json_encode($rows = $s->fetchAll(PDO::FETCH_NUM)), ' ', json_encode($names), ' ', $s->rowCount(), "\n";
        $s = $lite->prepare($q);
        if ($arg !== null) {
            $s->bindValue(1, $arg);
        }
        $r = $s->execute();
        $same = [];
        while ($row = $r->fetchArray(SQLITE3_NUM)) {
            $same[] = $row;
        }
        if ($same !== $rows) {
            echo '    SQLite3: ', json_encode($same), "\n";
        }
        $r = $s = null;
    }
    foreach (['SELECT changes(), total_changes()', 'SELECT * FROM t', 'SELECT * FROM log'] as $q) {
        echo "  $q => ", $rows = json_encode($pdo->query($q)->fetchAll(PDO::FETCH_NUM)), "\n";
        $r = $lite->query($q);
        $same = [];
        while ($row = $r->fetchArray(SQLITE3_NUM)) {
            $same[] = $row;
        }
        echo json_encode($same) === $rows ? '' : '    SQLite3: ' . json_encode($same) . "\n";
    }
}
// Statements in a trigger that do nothing to a view: with RETURNING the same event is taken there too
foreach (['UPDATE v SET a = 5 WHERE id < 3', 'DELETE FROM v WHERE id < 3', 'INSERT INTO v(a) VALUES(7)'] as $outer) {
    foreach (['UPDATE v SET b = 1 WHERE id = 1', 'UPDATE v SET a = 1 WHERE id = 1', 'DELETE FROM v WHERE id = 1', 'INSERT INTO v(b) VALUES(8)', 'UPDATE w SET x = 1'] as $inner) {
        foreach (['', ' RETURNING a'] as $returning) {
            $pdo = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
            $event = strtok($outer, ' ') . (str_starts_with($outer, 'UPDATE') ? ' OF a' : '');
            $pdo->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a, b); INSERT INTO t VALUES(1, 1, 1), (2, 2, 2); CREATE TABLE log(x); CREATE VIEW v AS SELECT * FROM t; CREATE VIEW w AS SELECT a AS x FROM t;
                CREATE TRIGGER wd INSTEAD OF DELETE ON w BEGIN SELECT 1; END; CREATE TRIGGER o INSTEAD OF $event ON v BEGIN INSERT INTO log VALUES(1); $inner; END");
            $s = $pdo->query($outer . $returning);
            echo "$outer$returning, in the trigger $inner: ", $s ? json_encode($s->fetchAll(PDO::FETCH_COLUMN)) : $pdo->errorInfo()[2];
            $s = null;
            echo ' ', $pdo->query('SELECT count(*) FROM log')->fetchColumn(), "\n";
        }
    }
}
