<?php // The functions an authorizer is asked for: none where a statement has an operator, a CAST or DISTINCT with a collation.
foreach (['SQLite3', 'Pdo'] as $api) {
    $d = $api === 'SQLite3' ? new SQLite3(':memory:') : new Pdo\Sqlite('sqlite::memory:');
    $d->exec("CREATE TABLE t(a TEXT, b BLOB, n INT)");
    $d->exec("INSERT INTO t VALUES('x', x'79', 1), ('X', x'e9', 2)");
    $d->exec("CREATE VIRTUAL TABLE f USING fts5(body, tag)");
    $d->exec("INSERT INTO f VALUES('one two', 'three')");
    $d->exec("CREATE VIRTUAL TABLE f4 USING fts4(body)");
    $d->exec("INSERT INTO f4 VALUES('one two')");
    $d->createCollation('ci', 'strcasecmp');
    $d->createFunction('mine', fn($x) => $x, 1);
    $asked = [];
    $only = null;
    $d->setAuthorizer(function ($code, $first, $second) use (&$asked, &$only) {
        if ($code !== SQLite3::FUNCTION) return SQLite3::OK;
        $asked[] = $second;
        return $only === null || in_array($second, $only) ? SQLite3::OK : SQLite3::DENY;
    });
    $run = function (string $sql) use ($d, &$asked) {
        $asked = [];
        try {
            $r = @$d->query($sql);
            $row = $r instanceof PDOStatement ? $r->fetch(PDO::FETCH_NUM) : ($r ? $r->fetchArray(SQLITE3_NUM) : $d->lastErrorMsg());
        } catch (Exception $e) {
            $row = $e->getMessage();
        }
        echo $sql, "\n  ", implode(' ', $asked), ' => ', is_array($row) ? implode(',', array_map(fn($v) => bin2hex((string) $v), $row)) : json_encode($row), "\n";
    };
    echo "-- $api\n";
    foreach ([
        'SELECT CAST(b AS TEXT), CAST(a AS BLOB), CAST(n AS varchar(3)) FROM t',
        "SELECT a || CAST(b AS TEXT) || 'x' FROM t WHERE a || b = 'xy'",
        'SELECT DISTINCT a COLLATE ci FROM t',
        'SELECT count(DISTINCT a COLLATE ci) FROM t',
        'SELECT hex(CAST(b AS TEXT)), mine(a || b), group_concat(CAST(b AS TEXT)) FROM t',
        "UPDATE t SET a = CAST(b AS TEXT) || a WHERE n = 5",
        "DELETE FROM t WHERE CAST(b AS TEXT) || a = 'z'",
        "SELECT body FROM f WHERE f MATCH 'one'",
        "SELECT snippet(f, 0, '<', '>', '...', 5), highlight(f, 0, '<', '>'), bm25(f) < 0 FROM f WHERE f MATCH 'one'",
        "SELECT snippet(f4) FROM f4 WHERE body MATCH 'one'",
        "SELECT 1 FROM t WHERE a LIKE 'x' AND a GLOB 'x'",
    ] as $sql) $run($sql);
    // A list of those that are allowed.
    $only = ['upper', 'match'];
    foreach (["SELECT upper(a || '-' || CAST(b AS TEXT)) FROM t", 'SELECT lower(a || b) FROM t', "SELECT body FROM f WHERE f MATCH 'one'", "SELECT highlight(f, 0, '<', '>') FROM f WHERE f MATCH 'one'"] as $sql) $run($sql);
}
