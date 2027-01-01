<?php // LIKE and GLOB with a pattern that begins with letters read the part of an index that begins with them: the rows come in its order.
$d = new SQLite3(':memory:');
@$d->enableExceptions(false);
$words = ['abc', 'ABD', 'abcd', 'Abc1', 'b', 'ABC', 'ab', 'a', 'abd', 'aBcE', '@x', '@y', 'A', '[1', 'z', 'é', 'éa', '12', '1a', '-', '-1', '%a', 'a%b', 'a_b', '', 'abc%', 'ab\\c'];
foreach (['TEXT', 'TEXT COLLATE NOCASE', 'BLOB', 'INT COLLATE NOCASE', 'NUMERIC'] as $n => $type) {
    $d->exec("CREATE TABLE t$n(id INTEGER PRIMARY KEY, x $type, y)");
    foreach ($words as $i => $w) {
        $w = SQLite3::escapeString($w);
        $d->exec("INSERT INTO t$n(x, y) VALUES('$w', $i % 3)");
        if ($i % 7 == 0) $d->exec("INSERT INTO t$n(x, y) VALUES($i, 1), (NULL, 2), ($i.5, 0)");
    }
}
$ask = function (string $sql) use (&$d) {
    $r = @$d->query($sql);
    echo $sql, ': ';
    if (!$r) { echo $d->lastErrorMsg(), "\n"; return; }
    while ($row = $r->fetchArray(SQLITE3_NUM)) echo implode('/', $row), ' ';
    echo "\n";
};
$indexes = ['(x)', '(x COLLATE NOCASE)', '(x COLLATE NOCASE DESC)', '(y, x COLLATE NOCASE)', '(x DESC, y)', '(x COLLATE NOCASE) WHERE y > 0', '(y, x)'];
$patterns = ["LIKE 'abc%'", "LIKE 'ABC%'", "LIKE 'a%'", "LIKE 'abc'", "LIKE 'ab_%'", "LIKE '@%'", "LIKE '1%'", "LIKE '12'", "LIKE '-%'", "LIKE '/%'", "LIKE '%a'", "LIKE 'a%b'", "LIKE 'é%'", "LIKE 'a\\%%' ESCAPE '\\'", "LIKE 'a\\_%' ESCAPE '\\'", "LIKE '\\' ESCAPE '\\'", "LIKE 'abc%' ESCAPE '%'", "GLOB 'abc*'", "GLOB 'A*'", "GLOB 'a?c*'", "GLOB '[a]*'", "GLOB 'z'", "GLOB '1*'", "NOT LIKE 'a%'", "LIKE ''", "LIKE NULL", "LIKE 'a' || '%'", "LIKE 'Z%'", "LIKE '9%'"];
foreach ($indexes as $i => $index) {
    for ($t = 0; $t < 5; $t++) $d->exec("CREATE INDEX i$t ON t$t$index");
    foreach ([0, 1] as $exact) {
        if ($exact && $i > 2) continue;
        $d->exec("PRAGMA case_sensitive_like = $exact");
        foreach ($patterns as $p) for ($t = 0; $t < 5; $t++) $ask("SELECT id, x FROM t$t WHERE x $p");
    }
    $d->exec('PRAGMA case_sensitive_like = 0');
    foreach (["y = 1 AND x LIKE 'a%'", "y = 1 AND x GLOB 'a*'", "y > 0 AND x LIKE 'a%'", "x LIKE 'a%' OR x LIKE 'é%'", "x LIKE 'a%' AND x > 'abc'", "x LIKE 'a%' AND x LIKE '%c%'", "y IN (0, 2) AND x LIKE 'ab%'"] as $w)
        for ($t = 0; $t < 5; $t++) { $ask("SELECT id, x FROM t$t WHERE $w"); $ask("SELECT id, x FROM t$t WHERE $w ORDER BY x DESC"); }
    for ($t = 0; $t < 5; $t++) { $ask("SELECT a.id, b.id FROM t$t a JOIN t$t b ON b.x LIKE 'ab%' WHERE a.x GLOB 'ab*' AND a.y = b.y"); $ask("SELECT a.id, b.id FROM t$t a LEFT JOIN t$t b ON b.x LIKE 'ab%' AND a.y = b.y WHERE a.id < 9"); $d->exec("DROP INDEX i$t"); }
}
echo "an application's function\n";
$d->exec('CREATE INDEX i1 ON t1(x)');
$d->createFunction('like', fn($p, $x) => $x === 'b');
$ask("SELECT id, x FROM t1 WHERE x LIKE 'a%'");
$d->createFunction('like', fn($p, $x) => $x === 'b', 2);
$ask("SELECT id, x FROM t1 WHERE x LIKE 'a%'");
echo "COLLATE in a condition\n";
$d = new SQLite3(':memory:');
foreach (['TEXT', 'TEXT COLLATE NOCASE'] as $n => $type) {
    $d->exec("CREATE TABLE c$n(id INTEGER PRIMARY KEY, x $type, y INT); CREATE INDEX cn$n ON c$n(x COLLATE NOCASE, y); CREATE INDEX cb$n ON c$n(x COLLATE BINARY DESC)");
    foreach (['b', 'A', 'a', 'B', 'c', 'a', 'Z', 'z ', 'z'] as $i => $w) $d->exec("INSERT INTO c$n(x, y) VALUES('$w', $i)");
    foreach (["x COLLATE NOCASE = 'a'", "x COLLATE BINARY = 'a'", "x = 'a' COLLATE NOCASE", "x = 'a' COLLATE BINARY", "x COLLATE NOCASE > 'a'", "x COLLATE BINARY > 'a'", "x COLLATE NOCASE IN ('a', 'Z')", "x COLLATE BINARY IN ('a', 'Z')", "x COLLATE RTRIM = 'z'", "'a' = x COLLATE NOCASE", "(x COLLATE NOCASE) BETWEEN 'a' AND 'b'", "x COLLATE NOCASE = 'a' AND y > 1", "x COLLATE NOCASE IS 'A'", "x COLLATE NOCASE = 'a' OR x COLLATE BINARY > 'Z'"] as $w) { $ask("SELECT id, x FROM c$n WHERE $w"); $ask("SELECT x, id FROM c$n WHERE $w ORDER BY x"); }
}
