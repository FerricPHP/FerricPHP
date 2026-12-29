<?php // ALTER, VACUUM and other connections with INSTEAD OF triggers
$base = "CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT, z); CREATE TABLE o(k, m); CREATE TABLE log(what, x); INSERT INTO t VALUES(1, 'x', 'bx', 0), (2, 'y', 'by', 0);";
$sets = [
    'plain' => "CREATE VIEW v AS SELECT id, a FROM t; CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO t(id, a) VALUES(new.id, new.a); INSERT INTO log VALUES('i', new.a); END;",
    'star' => "CREATE VIEW v AS SELECT * FROM o; CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES(new.k, new.m); END;",
    'named' => "CREATE VIEW v(x, y) AS SELECT id, a FROM t; CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO t(id, a) VALUES(new.x, new.y); INSERT INTO log SELECT 'i', a FROM t WHERE id = new.x; END;
        CREATE TRIGGER u INSTEAD OF UPDATE OF y ON v WHEN old.x > 0 BEGIN UPDATE t SET a = new.y WHERE id = old.x; UPDATE v SET y = 1 WHERE x = 77; END;",
];
$alter = [
    'ALTER TABLE o RENAME COLUMN m TO m2', 'ALTER TABLE t RENAME COLUMN z TO z2', 'ALTER TABLE t RENAME COLUMN a TO a2', 'ALTER TABLE t RENAME COLUMN id TO id2',
    'ALTER TABLE log RENAME COLUMN x TO x2', 'ALTER TABLE t DROP COLUMN z', 'ALTER TABLE t DROP COLUMN b', 'ALTER TABLE t RENAME TO t2', 'ALTER TABLE o ADD COLUMN n',
];
$do = function (string $sql) use (&$db): string {
    return $db->exec($sql) === false ? $db->errorInfo()[2] : 'ok';
};
$texts = function () use (&$db): string {
    return "\n    " . implode("\n    ", $db->query('SELECT sql FROM sqlite_schema')->fetchAll(PDO::FETCH_COLUMN));
};
foreach ($sets as $name => $set) {
    foreach ($alter as $sql) {
        foreach ([false, true] as $inside) {
            $db = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
            $db->exec($base . $set);
            $was = $texts();
            if ($inside) {
                $db->exec("BEGIN; INSERT INTO o VALUES('kept', 0)");
            }
            echo $inside ? '  in a transaction: ' : "$name: ", $sql, ' => ', $do($sql);
            echo $texts() === $was ? ', as it was' : ($inside ? '' : $texts()), "\n";
            if ($inside) {
                $db->exec('COMMIT');
            }
            echo '  writes: ', $do('INSERT INTO v VALUES(9, 8)'), ', ', $do('UPDATE v SET y = 5 WHERE x = 1'), ' ', json_encode($db->query('SELECT count(*) FROM log UNION ALL SELECT count(*) FROM o')->fetchAll(PDO::FETCH_COLUMN)), "\n";
        }
    }
}
$file = "$argv[1]/v.db";
$db = new PDO("sqlite:$file", null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
$other = new PDO("sqlite:$file");
$db->exec($base . $sets['named']);
$other->exec("INSERT INTO v VALUES(5, 'other')");
echo 'VACUUM: ', $do('VACUUM'), "\nINTO: ", $do("VACUUM INTO '$file-2'"), "\n";
foreach ([$db, $other, new PDO("sqlite:$file-2")] as $n => $c) {
    $c->exec("INSERT INTO v VALUES(1$n, 'after')");
    $c->exec("UPDATE v SET y = 'new' WHERE x = 5");
    echo json_encode($c->query("SELECT id, a FROM t WHERE id > 2")->fetchAll(PDO::FETCH_NUM)), ' ', $c->query('PRAGMA integrity_check')->fetchColumn(), "\n";
    echo '    ', implode("\n    ", $c->query("SELECT sql FROM sqlite_schema WHERE type = 'trigger'")->fetchAll(PDO::FETCH_COLUMN)), "\n";
}
$other->exec('DROP TRIGGER i');
echo $do('INSERT INTO v VALUES(20, 20)'), "\n";
// EXPLAIN runs nothing and shows only names that are in the schema
$db->exec("CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO t(a) VALUES(new.y); END");
foreach (['EXPLAIN ', 'EXPLAIN QUERY PLAN '] as $explain) {
    foreach (['INSERT INTO v VALUES(1, 2)', 'UPDATE v SET y = 1', 'INSERT INTO v(y) VALUES(1) RETURNING y', 'CREATE TRIGGER j INSTEAD OF DELETE ON v BEGIN SELECT 1; END', 'DROP TRIGGER i', 'DROP VIEW v'] as $sql) {
        $s = $db->query($explain . $sql);
        $rows = $s ? serialize($s->fetchAll(PDO::FETCH_NUM)) : '';
        $s = null;
        echo $explain, $sql, ': ', $rows === '' ? $db->errorInfo()[2] : 'ok', preg_match('/\0|ferric/', $rows) ? ', with a hidden name' : '', "\n";
    }
}
echo json_encode($db->query("SELECT name FROM sqlite_schema WHERE type <> 'table' ORDER BY name")->fetchAll(PDO::FETCH_COLUMN)), ' ', $db->query('SELECT count(*) FROM t')->fetchColumn(), "\n";
// Views of an attached database, whose names `main` may have too
$db = null;
$sets = [
    'attached' => ["CREATE VIEW o.w AS SELECT a, c AS k FROM n; CREATE TRIGGER o.wi INSTEAD OF INSERT ON w BEGIN INSERT INTO n(a, c) VALUES(new.a, new.k); INSERT INTO log SELECT c FROM n; END;", 'INSERT INTO o.w(a) VALUES(5)'],
    'star' => ["CREATE VIEW o.w AS SELECT * FROM n; CREATE TRIGGER o.wi INSTEAD OF DELETE ON \"w\" WHEN old.d IS NULL BEGIN INSERT INTO log VALUES(old.c); END;", 'DELETE FROM o.w'],
    'both' => ["CREATE TABLE n(a, c); CREATE VIEW w AS SELECT c FROM n; CREATE TRIGGER wi INSTEAD OF INSERT ON w BEGIN SELECT 1; END; CREATE VIEW o.w AS SELECT a, c AS k FROM n; CREATE TRIGGER o.wi INSTEAD OF UPDATE OF k ON w BEGIN SELECT old.a, new.k; END;", 'UPDATE o.w SET k = 1'],
    'temp' => ["CREATE TABLE own(x); CREATE VIEW o.w AS SELECT a, c AS k FROM n; CREATE TEMP TRIGGER wt INSTEAD OF INSERT ON o.w BEGIN INSERT INTO own VALUES(new.k); END;", 'INSERT INTO o.w(k) VALUES(5)'],
];
$n = 0;
foreach ($sets as $name => [$set, $write]) {
    foreach (['n RENAME COLUMN c TO e', 'n RENAME COLUMN d TO e', 'n DROP COLUMN d', 'n RENAME TO m', 'log RENAME COLUMN x TO y'] as $sql) {
        foreach ([false, true] as $again) {
            $file = "$argv[1]/o" . $n++;
            $open = function () use ($file): PDO {
                $db = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
                $db->exec("ATTACH '$file' AS o");
                return $db;
            };
            $db = $open();
            $db->exec("CREATE TABLE o.n(a, c, d); CREATE TABLE o.log(x); INSERT INTO o.n VALUES(1, 2, NULL); $set");
            if ($again) {
                if ($name === 'temp') {
                    continue;
                }
                $db = $open();
            }
            echo $name, $again ? ', opened again: ' : ': ', $do("ALTER TABLE o.$sql"), ', ', $do($write), ' ', $db->query('SELECT count(*) FROM o.log')->fetchColumn(), "\n";
            foreach ($again ? [] : $db->query("SELECT sql FROM o.sqlite_schema WHERE type <> 'table'")->fetchAll(PDO::FETCH_COLUMN) as $text) {
                echo "    $text\n";
            }
            foreach ($again ? [] : $db->query('SELECT sql FROM sqlite_temp_schema')->fetchAll(PDO::FETCH_COLUMN) as $text) {
                echo '    a trigger ', preg_match('/ON \S+/', $text, $of) ? $of[0] : $text, "\n";
            }
            $db = null;
            echo '  ', (new PDO("sqlite:$file"))->query('PRAGMA integrity_check')->fetchColumn(), preg_match('/\0m\d|main\./', file_get_contents($file)) ? ', a name of ours' : '', "\n";
        }
    }
}
// Beside a view of `temp` there is still no such table in `main`; two triggers have the same text
$db = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
$db->exec("ATTACH ':memory:' AS o; CREATE TABLE t(a, b); CREATE TABLE o.n(a, b); CREATE TEMP TABLE s(c); CREATE TEMP VIEW w AS SELECT c FROM s; CREATE VIEW o.w AS SELECT a, b FROM n");
foreach (['temp', 'o'] as $in) {
    $db->exec("CREATE TRIGGER $in.i INSTEAD OF INSERT ON w BEGIN SELECT 1; END");
}
foreach (['main.w RENAME COLUMN c TO d', 'main.w DROP COLUMN c', 'w RENAME COLUMN c TO d', 'o.w RENAME COLUMN a TO d', 'o.w DROP COLUMN a', 'o.nope RENAME COLUMN a TO d', 'o.n RENAME COLUMN b TO d', 't RENAME COLUMN b TO d', 'o.n RENAME COLUMN d TO b', 'o.n DROP COLUMN nope'] as $sql) {
    echo $sql, ': ', $do("ALTER TABLE $sql"), ', ', $do('INSERT INTO o.w(a) VALUES(1)'), ', ', $do('INSERT INTO temp.w VALUES(1)'), "\n";
}
echo json_encode($db->query("SELECT sql FROM o.sqlite_schema UNION ALL SELECT sql FROM sqlite_schema UNION ALL SELECT sql FROM sqlite_temp_schema WHERE type = 'table'")->fetchAll(PDO::FETCH_COLUMN)), "\n";
