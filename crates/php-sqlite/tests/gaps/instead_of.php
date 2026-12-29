<?php // INSTEAD OF triggers: what they do, one line for each statement
$file = "$argv[1]/i.db";
function open(): void
{
    global $db, $file;
    $db = null;
    $db = new PDO("sqlite:$file", null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
}
function q(string $sql, ?array $args = null): void
{
    global $db;
    $s = $db->prepare($sql);
    if ($s && $s->execute($args)) {
        $rows = json_encode($s->fetchAll(PDO::FETCH_NUM), JSON_PARTIAL_OUTPUT_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION);
        $out = preg_match('/^\s*(SELECT|PRAGMA)/i', $sql) ? $rows : $s->rowCount() . ($rows === '[]' ? '' : " $rows");
    } else {
        $out = 'error ' . implode(' ', array_slice(($s ?: $db)->errorInfo(), 1));
    }
    $s = null;
    echo '  ', $sql, $args ? ' ' . json_encode($args) : '', ' => ', $out, "\n";
}
function all(string ...$statements): void
{
    array_map(fn($sql) => q($sql), $statements);
}
function start(string $name, string $sql): void
{
    global $db, $file;
    $db = null;
    array_map('unlink', glob("$file*"));
    open();
    $db->exec($sql);
    echo "$name\n";
}
function schema(): void
{
    all('SELECT type, name, tbl_name, rootpage, sql FROM sqlite_schema');
}
$base = 'CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT); CREATE TABLE log(what, x, y); CREATE VIEW v AS SELECT id, a, b FROM t;';

start('writes', $base);
all(
    "CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO t VALUES(new.id, new.a, new.b); INSERT INTO log VALUES('ins', new.a, new.b); END",
    "CREATE TRIGGER u INSTEAD OF UPDATE ON v BEGIN UPDATE t SET a = new.a, b = new.b WHERE id = old.id; INSERT INTO log VALUES('upd', old.a, new.a); END",
    "CREATE TRIGGER d INSTEAD OF DELETE ON v BEGIN DELETE FROM t WHERE id = old.id; INSERT INTO log VALUES('del', old.a, old.b); END",
);
open();
schema();
all(
    "INSERT INTO v VALUES(1, 'x', 'y'), (2, 2.5, 'z')",
    'SELECT changes(), total_changes(), last_insert_rowid()',
    "UPDATE v SET a = a || '!' WHERE id > 0",
    'SELECT changes(), total_changes()',
    'DELETE FROM v WHERE id = 1',
    'SELECT * FROM t',
    'SELECT * FROM log',
);
q('INSERT INTO v(b, id) VALUES(?, ?)', ['bound', 7]);
q("INSERT INTO v(b, id) SELECT b || 'c', id + 10 FROM t");
q('UPDATE v SET b = ? WHERE id = ?', ['new', 7]);
q('DELETE FROM v WHERE id = ?', [2]);
all(
    'SELECT * FROM t',
    'INSERT INTO v DEFAULT VALUES',
    'REPLACE INTO v VALUES(1, 2, 3)',
    'INSERT OR IGNORE INTO v VALUES(1, 2, 3)',
    'INSERT OR REPLACE INTO v VALUES(1, 5, 5)',
    'SELECT * FROM t',
    'INSERT INTO v VALUES(1, 2)',
    'INSERT INTO v(nope) VALUES(1)',
    'UPDATE v SET nope = 1',
    'DELETE FROM v WHERE nope = 1',
    'WITH c(x) AS (VALUES(30)) INSERT INTO v SELECT x, x, x FROM c',
    'WITH c(x) AS (VALUES(30)) DELETE FROM v WHERE id IN c',
    'UPDATE v SET a = o.a + 1 FROM t AS o WHERE o.id = v.id',
    'UPDATE v SET (a, b) = (3, 4) WHERE id = 1',
    'UPDATE v SET (a, b) = (SELECT 5, 6) WHERE id = 7',
    'UPDATE v SET (a, b) = (3, 4, 5)',
    'INSERT INTO v(id) VALUES(1) ON CONFLICT DO NOTHING',
    'UPDATE v INDEXED BY x SET a = 1',
    'INSERT INTO main.v VALUES(40, 1, 1)',
    'SELECT * FROM t',
);

start('names', $base);
all(
    'CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER IF NOT EXISTS i INSTEAD OF INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER t2 INSTEAD OF INSERT ON t BEGIN SELECT 1; END',
    'CREATE TRIGGER t3 INSTEAD OF INSERT ON missing BEGIN SELECT 1; END',
    'CREATE TRIGGER i INSTEAD OF INSERT ON missing BEGIN SELECT 1; END',
    'CREATE TEMP TRIGGER t3 INSTEAD OF INSERT ON missing BEGIN SELECT 1; END',
    'CREATE TRIGGER t4 BEFORE INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER sqlite_x INSTEAD OF INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER main.m INSTEAD OF INSERT ON v BEGIN SELECT 1; END',
    'CREATE TRIGGER main.m2 INSTEAD OF INSERT ON temp.v BEGIN SELECT 1; END',
    "create   trigger  \"q n\"\n instead of insert on v begin select 'a''b'; /* c */ end ;",
    "CREATE TRIGGER [w] INSTEAD OF UPDATE OF a, b ON v FOR EACH ROW WHEN new.a > 1 BEGIN SELECT raise(ABORT, 'no'); END",
);
schema();
all('DROP TRIGGER i', 'DROP TRIGGER i', 'DROP TRIGGER IF EXISTS i', 'DROP TRIGGER main.m', 'DROP VIEW v');
open();
schema();

start('transactions', $base);
$make = 'CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES(1, 2, 3); END';
$write = 'INSERT INTO v VALUES(1, 2, 3)';
all('BEGIN', $make, $write, 'ROLLBACK', $write, 'SELECT * FROM log', 'BEGIN', 'SAVEPOINT s', $make, 'ROLLBACK TO s', $write, 'COMMIT');
schema();
all($make, 'BEGIN', 'DROP TRIGGER i', 'ROLLBACK', $write, 'SELECT * FROM log');

start('raise', $base);
q("CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('b', new.a, 0); SELECT CASE WHEN new.a = 1 THEN raise(ABORT, 'aborted') WHEN new.a = 2 THEN raise(IGNORE) WHEN new.a = 3 THEN raise(FAIL, 'failed') WHEN new.a = 4 THEN raise(ROLLBACK, 'rolled') END; INSERT INTO log VALUES('e', new.a, 0); END");
foreach ([0, 1, 2, 3] as $a) {
    q('INSERT INTO v(a) VALUES(9), (?), (8)', [$a]);
    all('SELECT * FROM log', 'DELETE FROM log');
}
all('BEGIN', "INSERT INTO log VALUES('mine', 0, 0)", 'INSERT INTO v(a) VALUES(4)', 'COMMIT', 'SELECT * FROM log');

start('order', $base);
all(
    "CREATE TRIGGER one INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('one', new.a, 0); END",
    "CREATE TEMP TRIGGER t1 INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('t1', new.a, 0); END",
    "CREATE TRIGGER two INSTEAD OF INSERT ON v WHEN new.a > 1 BEGIN INSERT INTO log VALUES('two', new.a, 0); END",
    "CREATE TEMP TRIGGER t2 INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('t2', new.a, 0); END",
    'INSERT INTO v(a) VALUES(1), (2)',
    'SELECT * FROM log',
    'DELETE FROM log',
    "CREATE TRIGGER ua INSTEAD OF UPDATE OF a ON v BEGIN INSERT INTO log VALUES('ua', old.a, new.a); END",
    "CREATE TRIGGER ub INSTEAD OF UPDATE OF b ON v BEGIN INSERT INTO log VALUES('ub', old.b, new.b); END",
    "INSERT INTO t VALUES(1, 'a', 'b')",
    'UPDATE v SET a = 5',
    'UPDATE v SET b = 5',
    'UPDATE v SET a = 5, b = a',
    'UPDATE v SET id = 5',
    'SELECT * FROM log',
);

start('triggers that write to views', $base . 'CREATE VIEW w AS SELECT a, b FROM v;');
all(
    'CREATE TRIGGER vi INSTEAD OF INSERT ON v BEGIN INSERT INTO t VALUES(new.id, new.a, new.b); END',
    'CREATE TRIGGER wi INSTEAD OF INSERT ON w BEGIN INSERT INTO v(a, b) VALUES(new.a, new.b); END',
    "CREATE TRIGGER ti AFTER INSERT ON t BEGIN INSERT INTO log VALUES('t', new.id, new.a); END",
    "CREATE TRIGGER li AFTER INSERT ON log WHEN new.what = 'go' BEGIN INSERT INTO w VALUES('from log', new.x); END",
    "INSERT INTO w VALUES('p', 'q')",
    "INSERT INTO log VALUES('go', 1, 2)",
    'SELECT * FROM t',
    'SELECT * FROM log',
    'SELECT last_insert_rowid(), changes(), total_changes()',
    // A trigger for another event doesn't matter.
    'CREATE TRIGGER ld AFTER UPDATE ON log BEGIN DELETE FROM w; END',
    "DELETE FROM log WHERE what = 'go'",
    "UPDATE log SET what = 'x'",
    // Neither view has one for UPDATE or DELETE.
    'CREATE TRIGGER bad INSTEAD OF INSERT ON v BEGIN DELETE FROM w; END',
    'INSERT INTO v(a) VALUES(1)',
);

start('values', "CREATE TABLE t(i INT, r REAL, s TEXT, n); CREATE TABLE log(x, y); INSERT INTO t VALUES(1, 1, 1, 1);
    CREATE VIEW v AS SELECT i, r, s, n, i + 1 AS e, CAST(n AS TEXT) AS c FROM t;
    CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES(typeof(new.i) || typeof(new.r) || typeof(new.s) || typeof(new.n), typeof(new.e) || typeof(new.c) || quote(new.r)); END;
    CREATE TRIGGER u INSTEAD OF UPDATE ON v BEGIN INSERT INTO log VALUES(typeof(new.i) || typeof(new.r) || typeof(new.s) || typeof(new.n), typeof(new.e) || typeof(new.c) || quote(old.r)); END;");
all(
    "INSERT INTO v VALUES('7', 7, 7, '7', '7', 7), (7, '7', '7', 7, 7, '7')",
    "UPDATE v SET i = '7', r = 7, s = 7, n = '7', e = '7', c = 7",
    'SELECT * FROM log',
    'DELETE FROM log',
    'DROP TRIGGER i',
    "CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES(quote(new.n), typeof(new.n)); END",
    "INSERT INTO v(n) VALUES(1e999), (1.0), (0.1), (x'00ff'), (-9223372036854775808), (-0.0), ('a''b'), (NULL)",
    'SELECT * FROM log',
    "CREATE VIEW \"n n\"(\"a b\", \"x\"\"y\", [select]) AS SELECT i, r, s FROM t",
    "CREATE TRIGGER ni INSTEAD OF INSERT ON \"n n\" BEGIN INSERT INTO log SELECT new.\"a b\", new.\"x\"\"y\" || new.[select]; END",
    "INSERT INTO \"N N\" VALUES(1, 2, 3)",
    "INSERT INTO \"n n\"(\"X\"\"Y\") VALUES(4)",
    'SELECT * FROM log WHERE x = 1',
    'CREATE TABLE k(a TEXT COLLATE NOCASE, b)',
    "INSERT INTO k VALUES('X', 'X')",
    'CREATE VIEW kv AS SELECT * FROM k',
    "CREATE TRIGGER ku INSTEAD OF UPDATE ON kv WHEN new.a = 'y' BEGIN INSERT INTO log VALUES(old.a = 'x', old.b = 'x'); END",
    "UPDATE kv SET a = 'Y'",
    'SELECT * FROM log WHERE typeof(x) = typeof(y)',
);

start('rowid', $base);
all(
    "CREATE TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('i', new.rowid, new.a); END",
    'INSERT INTO v(a) VALUES(1)',
    'INSERT INTO v VALUES(1, 2, 3)',
    'INSERT INTO v VALUES(1, 2)',
    'INSERT INTO v SELECT 1, 2, 3',
    'INSERT INTO v(rowid, a) VALUES(7, 2), (NULL, 3)',
    'INSERT INTO v(a, _rowid_) SELECT 4, 8',
    'INSERT INTO v DEFAULT VALUES',
    "CREATE TRIGGER d INSTEAD OF DELETE ON v BEGIN INSERT INTO log VALUES('d', old.id, old.a); INSERT INTO v(oid) VALUES(old.id + 100); END",
    'INSERT INTO t VALUES(1, 1, 1)',
    'DELETE FROM v',
    'SELECT * FROM log',
);

start('other databases', $base);
all(
    "CREATE TRIGGER temp.named INSTEAD OF DELETE ON v BEGIN INSERT INTO log VALUES('named', old.a, 0); END",
    'INSERT INTO t VALUES(1, 1, 1)',
    'DELETE FROM v',
    "CREATE TEMP TRIGGER i INSTEAD OF INSERT ON v BEGIN INSERT INTO log VALUES('temp', new.a, 0); END",
    'INSERT INTO v(a) VALUES(1)',
    'SELECT name, tbl_name, sql FROM sqlite_temp_schema',
    'CREATE TEMP VIEW tv AS SELECT a FROM t',
    "CREATE TEMP TRIGGER j INSTEAD OF INSERT ON tv BEGIN INSERT INTO log VALUES('tv', new.a, 0); END",
    'INSERT INTO tv(a) VALUES(1)',
    'SELECT * FROM log',
    'DROP VIEW v',
    'SELECT name FROM sqlite_temp_schema',
);
schema();
open();
q('INSERT INTO v(a) VALUES(1)');
$db->exec("ATTACH '$file-2' AS other");
all(
    'CREATE TABLE other.o(a)',
    'CREATE VIEW other.ov AS SELECT a FROM o',
    'CREATE TRIGGER other.oi INSTEAD OF INSERT ON ov BEGIN INSERT INTO o SELECT new.a + count(*) FROM o; END',
    'INSERT INTO other.ov VALUES(5)',
    'INSERT INTO ov VALUES(6)',
    'SELECT * FROM other.o',
    'SELECT type, name, tbl_name, sql FROM other.sqlite_schema',
);

// A trigger that writes to its own view isn't fired again, whatever columns it sets.
start('within itself', $base . "INSERT INTO t VALUES(1, 5, 'one'), (2, 'x', NULL)");
all(
    "CREATE TRIGGER a INSTEAD OF UPDATE ON v WHEN new.a > 2 BEGIN UPDATE v SET b = new.a WHERE id = 1; INSERT INTO log VALUES('a', old.id, new.b); END",
    "CREATE TRIGGER b INSTEAD OF UPDATE OF b, a ON v BEGIN INSERT INTO log VALUES('b', old.id, new.b); UPDATE v SET id = 3 WHERE id = 2; END",
    "CREATE TRIGGER c INSTEAD OF UPDATE OF id ON v BEGIN INSERT INTO log VALUES('c', old.id, new.id); UPDATE v SET a = 9 WHERE id = 1; END",
    "UPDATE v SET id = '2'",
    'SELECT * FROM log',
    'DELETE FROM log',
    "UPDATE v SET b = id || 'n' RETURNING id, b",
    'SELECT * FROM log',
    'SELECT changes(), total_changes()',
);
// Views with many columns
foreach ([900, 1100, 1999] as $count) {
    $db = new PDO('sqlite::memory:', null, null, [PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
    $columns = implode(', ', array_map(fn($i) => "c$i", range(1, $count)));
    $db->exec("CREATE TABLE m($columns); INSERT INTO m(c1, c$count) VALUES(1, 'last'); CREATE TABLE log(x, y); CREATE VIEW mv AS SELECT * FROM m;
        CREATE TRIGGER u INSTEAD OF UPDATE ON mv WHEN old.c1 = 1 BEGIN UPDATE m SET c2 = new.c2 || old.c1; INSERT INTO log SELECT new.c$count, count(*) FROM m WHERE c1 = new.c1; UPDATE mv SET c5 = 6; END;
        CREATE TRIGGER uf INSTEAD OF UPDATE OF c5 ON mv BEGIN INSERT INTO log VALUES('c5', new.c5); END; CREATE TRIGGER i INSTEAD OF INSERT ON mv BEGIN INSERT INTO m(c1) VALUES(new.c$count); END");
    foreach (['UPDATE mv SET c2 = 5', 'UPDATE mv SET c5 = c1 + 1, c4 = c2', "INSERT INTO mv(c$count) VALUES(8)"] as $sql) {
        echo "$count columns, $sql: ", $db->exec($sql) === false ? $db->errorInfo()[2] : 'ok', ' ', json_encode([$db->query('SELECT c1, c2, c4, c5 FROM m')->fetchAll(PDO::FETCH_NUM), $db->query('SELECT * FROM log')->fetchAll(PDO::FETCH_NUM)]), "\n";
    }
}
