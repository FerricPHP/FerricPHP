<?php // A LEFT JOIN of a table that the query doesn't read, and that has at most one row for each, isn't done: what its condition calls isn't called
$d = new SQLite3(':memory:');
$d->exec("CREATE TABLE u(id INTEGER PRIMARY KEY, t_id, n TEXT, k TEXT); CREATE TABLE t(id INTEGER PRIMARY KEY, a INT, c TEXT UNIQUE, d TEXT COLLATE NOCASE UNIQUE, e INT NOT NULL, f INT NOT NULL, g INT, UNIQUE(e, f), UNIQUE(a, g));
    CREATE TABLE w(k TEXT PRIMARY KEY, v INT) WITHOUT ROWID; CREATE TABLE p(x INT); CREATE UNIQUE INDEX px ON p(x) WHERE x > 2; CREATE VIEW v AS SELECT u.id, n, t.a, t.c FROM u LEFT JOIN t ON t.id=u.t_id");
foreach ([[1, 1, 'a', 'x'], [2, 3, 'B', 'y'], [3, '2', 'b', null], [4, null, 'c', 'z'], [5, 9, null, 'x']] as [$id, $t, $n, $k]) $d->exec("INSERT INTO u VALUES($id, " . var_export($t, true) . ', ' . var_export($n, true) . ', ' . var_export($k, true) . ')');
$d->exec("INSERT INTO t VALUES(1, 5, 'a', 'A', 1, 1, NULL), (2, 5, 'b', 'B', 1, 2, NULL), (3, 7, 'c', 'C', 2, 1, 1); INSERT INTO w VALUES('x', 1), ('y', 2); INSERT INTO p VALUES(1), (1), (3), (5)");
$calls = 0;
$d->createFunction('f', function ($v) use (&$calls) { $calls++; return $v; });
$joins = ['t ON t.id=f(u.t_id)', 't ON f(u.t_id)=t.id AND t.a=5', 't ON t.c=f(u.n)', 't ON t.c=f(u.n) COLLATE NOCASE', 't ON t.d=f(u.n)', 't ON t.d=f(u.n) COLLATE BINARY', 't ON t.e=f(1) AND t.f=f(1)', 't ON t.e=f(1)', 't ON t.a=f(5) AND t.g=f(1)',
    't ON t.id=f(t.a)', 't ON t.id>f(1)', 't NOT INDEXED ON t.c=f(u.n)', 't INDEXED BY sqlite_autoindex_t_1 ON t.c=f(u.n)', 'w ON w.k=f(u.k)', 'w ON w.v=f(1)', 'p ON p.x=f(u.id)', 'p ON p.rowid=f(u.id)', 't USING(id)', 't ON t.id=(SELECT f(u.t_id))',
    't ON t.id=f(u.t_id) LEFT JOIN w ON w.k=f(t.c)', 't ON t.id=f(u.t_id) LEFT JOIN w ON w.k=f(u.k)', 't ON t.id=f(u.t_id) JOIN p ON p.x=u.id', 't ON t.c=f(u.id)', 't ON t.id=(SELECT f(1)) LEFT JOIN w ON w.v=(SELECT f(1))', 't ON t.id=f(u.t_id) LEFT JOIN p ON p.x=(SELECT f(t.a)) LEFT JOIN w ON w.k=f(u.k)'];
foreach ($joins as $join) {
    foreach (['SELECT u.n FROM u', 'SELECT DISTINCT u.n FROM u', 'SELECT u.id FROM u ORDER BY', 'SELECT count(*) FROM u', 'SELECT u.n FROM u GROUP BY', 'SELECT u.n FROM u LIMIT', 'SELECT u.n, (SELECT f(t.rowid)) FROM u', 'SELECT (SELECT max(n) FROM (SELECT u.n FROM u)) FROM'] as $query) {
        $calls = 0;
        $from = "u LEFT JOIN $join";
        $query = match (true) {
            str_ends_with($query, 'ORDER BY') => "SELECT u.id FROM $from ORDER BY u.n, u.id",
            str_ends_with($query, 'GROUP BY') => "SELECT u.n FROM $from GROUP BY u.n",
            str_ends_with($query, 'LIMIT') => "SELECT u.n FROM $from LIMIT 2",
            str_ends_with($query, ')) FROM') => "SELECT (SELECT max(n) FROM (SELECT u.n FROM $from))",
            default => "$query LEFT JOIN $join",
        };
        $all = @$d->query($query);
        $shown = [];
        while ($all && $row = $all->fetchArray(SQLITE3_NUM)) $shown[] = implode('/', array_map(fn($v) => $v ?? 'NULL', $row));
        echo $query, ': ', $all ? implode(' ', $shown) : $d->lastErrorMsg(), " ($calls calls)\n";
    }
}
foreach (['SELECT n FROM v', 'SELECT id FROM v WHERE a IS NULL', 'SELECT DISTINCT n FROM v', 'SELECT v.n FROM v LEFT JOIN w ON w.k=f(v.n)', 'SELECT u.n FROM u LEFT JOIN v ON v.id=f(u.id)', 'SELECT u.n FROM u LEFT JOIN (SELECT id, f(a) AS a FROM t) s ON s.id=u.t_id',
    'DELETE FROM u WHERE id IN (SELECT u.id FROM u LEFT JOIN t ON t.id=f(u.t_id) WHERE u.id>4) RETURNING id', 'SELECT u.n FROM u RIGHT JOIN t ON t.id=f(u.t_id)', 'SELECT u.n FROM u FULL JOIN t ON t.id=f(u.t_id)', 'SELECT u.n FROM p LEFT JOIN u ON u.id=f(p.x) LEFT JOIN t ON t.id=f(u.t_id)'] as $query) {
    $calls = 0;
    $all = $d->query($query);
    echo $query, ':';
    while ($row = $all->fetchArray(SQLITE3_NUM)) echo ' ', implode('/', array_map(fn($v) => $v ?? 'NULL', $row));
    echo " ($calls calls)\n";
}
