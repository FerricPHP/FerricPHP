<?php
// Statements that write find a row by its text that isn't UTF-8 as a query
// does, wherever the row has it: beside a long value it is on another page.
$dir = $argv[1];
$long = str_repeat('l', 5000);
$name = fn(int $i): string => sprintf("%03d Z\xfcrich \xe9%s", $i, chr(0xe0 + $i % 5));
$q = fn(string $s): string => "'" . str_replace("'", "''", $s) . "'";
$x = fn(string $s): string => "CAST(X'" . bin2hex($s) . "' AS TEXT)";

// What writes, by the texts of rows 5, 6 and 7 of 20.
$a = $name(5); $b = $name(6); $c = $name(7);
$cases = [
    'update =' => "UPDATE t SET n = 1 WHERE a = {$q($a)}",
    'update = cast' => "UPDATE t SET n = 1 WHERE a = {$x($a)}",
    'update = other side' => "UPDATE t SET n = 1 WHERE {$q($a)} = a",
    'update = row' => "UPDATE t SET n = 1 WHERE (a, id) = ({$q($a)}, 5)",
    'update ==, other column' => "UPDATE t SET a = 'x' WHERE d == {$q($a)}",
    'update <>' => "UPDATE t SET n = 1 WHERE a <> {$q($a)}",
    'update IS' => "UPDATE t SET n = 1 WHERE a IS {$q($a)}",
    'update IS NOT' => "UPDATE t SET n = 1 WHERE a IS NOT {$q($a)}",
    'update IN' => "UPDATE t SET n = 1 WHERE a IN ({$q($a)}, {$q($c)})",
    'update NOT IN' => "UPDATE t SET n = 1 WHERE a NOT IN ({$q($a)}, {$q($c)})",
    'update BETWEEN' => "UPDATE t SET n = 1 WHERE a BETWEEN {$q($a)} AND {$q($c)}",
    'update <' => "UPDATE t SET n = 1 WHERE a < {$q($b)}",
    'update >= ascii' => "UPDATE t SET n = 1 WHERE a >= '018'",
    'update < ascii' => "UPDATE t SET n = 1 WHERE a < '003'",
    'update LIKE' => "UPDATE t SET n = 1 WHERE a LIKE '005%'",
    'update LIKE raw' => "UPDATE t SET n = 1 WHERE a LIKE {$q("%\xfcrich \xe9\xe1")}",
    'update LIKE characters' => "UPDATE t SET n = 1 WHERE a LIKE {$q("005 z_rich _\xe0")} OR a LIKE {$q("006 Z\xc3\xbcrich%")}",
    'update GLOB raw' => "UPDATE t SET n = 1 WHERE a GLOB {$q("00? Z[\xfa-\xfd]*\xe2")}",
    'update GLOB' => "UPDATE t SET n = 1 WHERE a GLOB '00[56]*'",
    'update CASE' => "UPDATE t SET n = CASE a WHEN {$q($a)} THEN 7 WHEN {$q($b)} THEN 8 ELSE n END",
    'update expression' => "UPDATE t SET n = 1 WHERE a || 'x' = {$q($a . 'x')}",
    'update typeof, length' => "UPDATE t SET n = length(a) WHERE typeof(a) = 'text'",
    'update substr, instr' => "UPDATE t SET n = instr(a, {$q("\xe9")}) WHERE substr(a, 5, 2) = {$q("Z\xfc")}",
    'update subquery' => "UPDATE t SET n = 1 WHERE a IN (SELECT v FROM u)",
    'update = subquery' => "UPDATE t SET n = 1 WHERE a = (SELECT v FROM u WHERE id = 2)",
    'update EXISTS' => "UPDATE t SET n = 1 WHERE EXISTS (SELECT 1 FROM u WHERE u.v = t.a)",
    'update other columns' => "UPDATE t SET n = 1 WHERE a = d",
    'update set subquery' => "UPDATE t SET n = (SELECT m FROM u WHERE u.v = t.a)",
    'update FROM' => "UPDATE t SET n = u.m FROM u WHERE u.v = t.a",
    'update copy' => "UPDATE t SET a = d || '!', d = a WHERE id BETWEEN 5 AND 6",
    'update count' => "UPDATE u SET m = (SELECT count(*) FROM t WHERE t.a = u.v), v = v",
    'update max' => "UPDATE u SET v = (SELECT max(a) FROM t), m = (SELECT count(DISTINCT a) FROM t)",
    'delete =' => "DELETE FROM t WHERE a = {$q($a)}",
    'delete IN' => "DELETE FROM t WHERE a IN ({$q($a)}, {$q($b)})",
    'delete BETWEEN' => "DELETE FROM t WHERE a BETWEEN {$q($a)} AND {$q($c)}",
    'delete LIKE' => "DELETE FROM t WHERE a LIKE {$q("005 Z\xfc%")}",
    'delete subquery' => "DELETE FROM t WHERE a IN (SELECT v FROM u)",
    'delete NOT EXISTS' => "DELETE FROM t WHERE NOT EXISTS (SELECT 1 FROM u WHERE v = a)",
    'delete double' => "DELETE FROM t WHERE id NOT IN (SELECT min(id) FROM t GROUP BY d)",
    'delete min' => "DELETE FROM t WHERE a = (SELECT min(a) FROM t WHERE a > {$q($b)})",
    'insert select' => "INSERT INTO w(a) SELECT a FROM t WHERE a >= {$q($a)} ORDER BY a LIMIT 3",
    'insert distinct' => "INSERT INTO w(a) SELECT DISTINCT d FROM t ORDER BY d DESC",
    'insert join' => "INSERT INTO w(a, n) SELECT t.a, u.m FROM t JOIN u ON u.v = t.a",
    'insert group' => "INSERT INTO w(a, n) SELECT d, count(*) FROM t GROUP BY d",
    'insert except' => "INSERT INTO w(a) SELECT a FROM t EXCEPT SELECT v FROM u",
    'create as' => "CREATE TABLE z AS SELECT a, typeof(a) AS k FROM t WHERE a < {$q($c)}",
    'upsert' => "INSERT INTO k(a, n) VALUES({$q($a)}, 1) ON CONFLICT(a) DO UPDATE SET n = n + 100",
    'upsert where' => "INSERT INTO k(a, n) VALUES({$q($a)}, 1) ON CONFLICT(a) DO UPDATE SET n = 100, a = a || '+' WHERE k.a = excluded.a AND k.d = {$q($a)}",
    'upsert select' => "INSERT INTO k(a, n) SELECT v, 9 FROM u WHERE true ON CONFLICT(a) DO UPDATE SET n = excluded.n",
    'insert or ignore' => "INSERT OR IGNORE INTO k(a, n) SELECT a, 77 FROM t",
    'insert unique' => "INSERT INTO k(a, n) VALUES({$q($a)}, 1)",
    'replace' => "REPLACE INTO k(a, n) VALUES({$q($a)}, 1), ({$q($b)}, 2)",
    'replace select' => "REPLACE INTO k(a, n) SELECT a, 5 FROM t WHERE id < 4",
    'update or replace' => "UPDATE OR REPLACE k SET a = {$q($a)} WHERE a = {$q($b)}",
    'trigger insert' => "INSERT INTO e(v) VALUES({$q($a)})",
    'trigger delete' => "DELETE FROM g WHERE id = 5",
    'trigger update' => "UPDATE g SET n = 3 WHERE id IN (5, 6)",
    'foreign parent' => "DELETE FROM p WHERE a = {$q($a)}",
    'foreign parent id' => "DELETE FROM p WHERE id = 6",
    'foreign parent update' => "UPDATE p SET a = 'new' WHERE id = 5",
    'foreign child' => "UPDATE f SET a = {$q($c)} WHERE id = 5",
    'foreign child bad' => "UPDATE f SET a = 'none' WHERE id = 5",
    'foreign child insert' => "INSERT INTO f(a) SELECT a FROM t WHERE id = 8",
    'returning' => "UPDATE t SET n = 1 WHERE a > {$q($name(18))} RETURNING id, hex(a), typeof(a), a = {$q($name(19))}",
    'update = blob' => "UPDATE t SET n = 1 WHERE a = X'" . bin2hex($a) . "'",
    'update arithmetic' => "UPDATE t SET n = a + 1 WHERE a - 1 IN (5, 6)",
    'update nocase' => "UPDATE t SET n = 1 WHERE a = {$q(strtolower($a))} COLLATE NOCASE",
    'update or fail' => "UPDATE OR FAIL k SET a = 'same', n = 5 WHERE a > {$q($name(17))}",
    'update or ignore' => "UPDATE OR IGNORE k SET a = d || 'x', n = 5 WHERE a > {$q($name(17))}",
    'create index' => "CREATE UNIQUE INDEX i ON t(a, n) WHERE a > '005'",
    'create index twice' => "CREATE UNIQUE INDEX i ON t(d)",
    'query LIKE' => "SELECT id FROM t WHERE a LIKE {$q("%éâ")} ORDER BY a DESC",
    'query join' => "SELECT t.id, hex(u.v) FROM t JOIN u ON u.v = t.a ORDER BY u.v",
    'query group' => "SELECT hex(d), count(*), max(length(a)) FROM t GROUP BY d HAVING d < {$q($c)}",
    'query union' => "SELECT hex(a) FROM t WHERE id < 7 INTERSECT SELECT hex(v) FROM u UNION ALL SELECT typeof(max(a)) FROM t",
    'delete returning' => "DELETE FROM t WHERE a LIKE '00_ Z%' RETURNING id, length(a)",
];

function make(string $file, bool $index, string $long, Closure $name): void
{
    $db = new PDO("sqlite:$file");
    $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, long TEXT, d TEXT, n INT)');
    $db->exec('CREATE TABLE u(id INTEGER PRIMARY KEY, v TEXT, long TEXT, m INT)');
    $db->exec('CREATE TABLE w(id INTEGER PRIMARY KEY, a TEXT, n INT)');
    $db->exec('CREATE TABLE k(id INTEGER PRIMARY KEY, long TEXT, a TEXT UNIQUE, d TEXT, n INT)');
    $db->exec('CREATE TABLE e(id INTEGER PRIMARY KEY, v TEXT)');
    $db->exec('CREATE TABLE zz(v)');
    $db->exec('CREATE TABLE g(id INTEGER PRIMARY KEY, long TEXT, a TEXT, n INT)');
    $db->exec('CREATE TABLE p(id INTEGER PRIMARY KEY, long TEXT, a TEXT UNIQUE)');
    $db->exec('CREATE TABLE f(id INTEGER PRIMARY KEY, long TEXT, a TEXT REFERENCES p(a) ON DELETE CASCADE ON UPDATE SET NULL)');
    $db->exec('CREATE TRIGGER ei AFTER INSERT ON e BEGIN UPDATE t SET n = 50 WHERE a = new.v; DELETE FROM u WHERE v = new.v; END');
    $db->exec('CREATE TRIGGER gd AFTER DELETE ON g BEGIN DELETE FROM t WHERE a = old.a; INSERT INTO w(a) VALUES(old.a); END');
    $db->exec("CREATE TRIGGER gu AFTER UPDATE ON g WHEN old.a < '006' BEGIN UPDATE t SET n = 60 WHERE a = new.a; END");
    if ($index) {
        $db->exec('CREATE INDEX ta ON t(a); CREATE INDEX td ON t(d, n); CREATE INDEX uv ON u(v); CREATE INDEX wa ON w(a); CREATE INDEX fa ON f(a)');
    }
    $db->beginTransaction();
    $in = ['t(a, long, d, n)' => 4, 'k(a, long, d, n)' => 4, 'g(long, a, n)' => 3, 'p(long, a)' => 2, 'f(long, a)' => 2, 'u(v, long, m)' => 3];
    $in = array_map(fn($to, $n) => $db->prepare("INSERT INTO $to VALUES(" . implode(', ', array_fill(0, $n, '?')) . ')'), array_keys($in), $in);
    for ($i = 1; $i <= 20; $i++) {
        $a = $name($i);
        $in[0]->execute([$a, $long, $name($i - $i % 2), 0]);
        $in[1]->execute([$a, $long, $a, 0]);
        $in[2]->execute([$long, $a, 0]);
        $in[3]->execute([$long, $a]);
        $in[4]->execute([$long, $a]);
        if ($i > 4 && $i < 9) {
            $in[5]->execute([$a, $long, $i * 10]);
        }
    }
    $db->commit();
}

function left(PDO $db): array
{
    $all = [];
    foreach ($db->query("SELECT name FROM sqlite_schema WHERE type = 'table' AND name <> 'zz' ORDER BY name")->fetchAll(PDO::FETCH_COLUMN) as $table) {
        foreach ($db->query("SELECT * FROM $table ORDER BY rowid")->fetchAll(PDO::FETCH_ASSOC) as $row) {
            unset($row['long']);
            $all[] = "$table " . implode(',', array_map(fn($v) => $v === null ? 'NULL' : preg_replace_callback('/[\x80-\xff]/', fn($m) => '\\' . bin2hex($m[0]), (string) $v), $row));
        }
    }
    return $all;
}

foreach (['plain', 'index', 'plain, changed', 'index, changed'] as $kind) {
    $index = str_starts_with($kind, 'index');
    $made = ($argv[2] ?? "$dir/writes") . ($index ? '-index.db' : '.db');
    if ($index && !isset($argv[2])) {
        // As `SQLite` wrote it.
        file_put_contents($made, gzdecode(file_get_contents(__DIR__ . '/raw_text_writes.db.gz')));
    } elseif (!file_exists($made)) {
        make($made, $index, $long, $name);
    }
    if (str_ends_with($kind, 'changed')) {
        copy($made, "$dir/changed.db");
        $made = "$dir/changed.db";
        $db = new PDO("sqlite:$made");
        $db->exec("UPDATE t SET n = 0, a = a || '' WHERE a LIKE '00%'; UPDATE k SET long = long || 'x' WHERE a > '010'; UPDATE u SET v = v; UPDATE g SET a = a WHERE id < 9");
        $db = null;
    }
    foreach ($cases as $what => $sql) {
        foreach (['exec', 'prepared', 'after reading', 'transaction'] as $how) {
            $file = "$dir/one.db";
            copy($made, $file);
            $db = new PDO("sqlite:$file");
            $db->exec('PRAGMA foreign_keys = ON');
            $before = left(new PDO("sqlite:$made"));
            $out = '';
            try {
                if ($how === 'after reading') {
                    $db->query('SELECT count(*), max(a) FROM t')->fetchAll();
                }
                if ($how === 'transaction') {
                    $db->beginTransaction();
                    $db->exec("INSERT INTO zz VALUES('first')");
                    $db->exec('UPDATE t SET n = n + 0 WHERE id = 9');
                }
                if ($how === 'exec') {
                    $out = $db->exec($sql);
                } else {
                    $s = $db->prepare($sql);
                    $s->execute();
                    $rows = $s->fetchAll(PDO::FETCH_NUM);
                    $out = $s->rowCount() . ($rows ? ' ' . implode(' ', array_map(fn($r) => implode('/', $r), $rows)) : '');
                    $s = null;
                }
                if ($how === 'transaction') {
                    $db->commit();
                }
            } catch (PDOException $e) {
                $out = $e->getMessage();
                $s = null;
                if ($db->inTransaction()) {
                    $db->commit();
                }
            }
            $db = null;
            $db = new PDO("sqlite:$file");
            $after = left($db);
            $check = $db->query('PRAGMA integrity_check')->fetchColumn();
            $db = null;
            unlink($file);
            $gone = array_map(fn($row) => strtok($row, ','), array_diff($before, $after));
            $new = array_diff($after, $before);
            $lines = "$out; $check" . ($gone ? '; without ' . implode(', ', $gone) : '')
                . (count($new) > 6 ? '; ' . count($new) . ' rows ' . md5(implode("\n", $new)) : implode('', array_map(fn($row) => "\n    $row", $new)));
            if ($how === 'exec' || ($how === 'prepared' && str_starts_with($sql, 'SELECT'))) {
                $first = $lines;
                echo "$kind, $what: $lines\n";
            } elseif (strstr($lines, ';') !== strstr($first, ';')) {
                echo "  $how: $lines\n";
            }
        }
    }
}
