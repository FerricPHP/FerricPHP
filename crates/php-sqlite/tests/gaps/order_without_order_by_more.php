<?php // More of the order that an index gives to the rows: two indexes, several terms, WITHOUT ROWID tables, ANALYZE, IN, writes with RETURNING
function show(SQLite3 $d, string $what, array $queries): void {
    foreach ($queries as $query) {
        $rows = @$d->query($query);
        $all = [];
        while ($rows && $row = $rows->fetchArray(SQLITE3_NUM)) $all[] = implode('/', array_map(fn($v) => $v ?? 'NULL', $row));
        echo "$what | $query: ", $rows ? implode(' ', $all) : $d->lastErrorMsg(), "\n";
    }
}
$rows = 'VALUES(3,2,5),(1,4,1),(4,1,3),(2,3,2),(1,2,4),(3,4,0),(NULL,1,6),(2,NULL,7)';
$reads = ['SELECT a FROM t', 'SELECT b FROM t', 'SELECT a,b FROM t', 'SELECT b,a FROM t WHERE c<>9', 'SELECT 1 FROM t WHERE a>0',
    'SELECT DISTINCT a,b FROM t', 'SELECT DISTINCT b,a FROM t', 'SELECT DISTINCT a FROM t WHERE c>1', 'SELECT DISTINCT b FROM t WHERE a>1', 'SELECT DISTINCT a+0 FROM t',
    'SELECT group_concat(DISTINCT a) FROM t', 'SELECT group_concat(DISTINCT b) FROM t WHERE c>0', 'SELECT group_concat(DISTINCT b) FROM t GROUP BY a',
    'SELECT a,b,count(*) FROM t GROUP BY a,b', 'SELECT a,b,count(*) FROM t GROUP BY b,a', 'SELECT b,sum(c) FROM t GROUP BY b', 'SELECT a,sum(c) FROM t GROUP BY a',
    'SELECT a,count(*) FROM t GROUP BY a ORDER BY count(*)', 'SELECT b,count(*) FROM t GROUP BY b ORDER BY 2 DESC', 'SELECT a FROM t GROUP BY a HAVING count(*)>1',
    'SELECT a,b FROM t WHERE a IN(1,2,3)', 'SELECT a,b FROM t WHERE b IN(4,2)', 'SELECT a,b,c FROM t WHERE a IN(3,1) AND b IN(2,4)', 'SELECT a,b FROM t WHERE a=3 AND b IN(4,2)',
    'SELECT a,b FROM t WHERE a IN(1,2,3) ORDER BY a DESC', 'SELECT a,b FROM t WHERE a IN(1,2,3) ORDER BY a', 'SELECT b,c FROM t WHERE b IN(1,2,4) ORDER BY b DESC LIMIT 3',
    'SELECT a,count(*) FROM t WHERE a IN(1,2,3) GROUP BY a', 'SELECT DISTINCT a FROM t WHERE a IN(1,2,3)', 'SELECT a FROM t WHERE a IN (SELECT b FROM t WHERE c>0)',
    'SELECT x.a,y.b FROM t x, t y WHERE x.a=y.b', 'SELECT x.a,y.a FROM t x LEFT JOIN t y ON y.a=x.b AND y.c>1', 'SELECT x.b,y.b FROM t x CROSS JOIN t y WHERE x.c=y.c',
    'SELECT DISTINCT x.a FROM t x, t y WHERE x.b=y.b', 'SELECT a FROM t UNION SELECT b FROM t', 'SELECT (SELECT a FROM t LIMIT 1)', 'SELECT a FROM t WHERE EXISTS(SELECT 1 FROM t y WHERE y.b=t.a)',
    'SELECT max(a),b FROM t', 'SELECT min(b),a FROM t', 'SELECT a FROM t LIMIT 2 OFFSET 1', 'SELECT a,row_number() OVER () FROM t', 'SELECT DISTINCT a,b FROM t LIMIT 3'];
$tables = ['(a,b,c)', '(a INT,b INT,c INT)', '(a INT,b TEXT,c INT)', '(a CHAR(40),b INT,c TEXT)', '(a INT,b INT,c INTEGER PRIMARY KEY)', '(a INT,b INT,c INT PRIMARY KEY) WITHOUT ROWID', '(a BLOB(8),b REAL,c ANY)'];
$indexes = ['i ON t(a); CREATE INDEX j ON t(b)', 'i ON t(b); CREATE INDEX j ON t(a)', 'i ON t(a,b); CREATE INDEX j ON t(a)', 'i ON t(b DESC,a)', 'i ON t(a DESC,b); CREATE INDEX j ON t(b DESC)', 'i ON t(a,b,c)', 'i ON t(c,b,a)', 'i ON t(a) WHERE b>1', 'i ON t(a+0); CREATE INDEX j ON t(b COLLATE NOCASE)'];
foreach ($tables as $table) {
    foreach ($indexes as $index) {
        foreach (['', 'ANALYZE'] as $analyze) {
            $d = new SQLite3(':memory:');
            $d->exec("CREATE TABLE t$table; CREATE INDEX $index; INSERT INTO t $rows; $analyze");
            show($d, "$table $index $analyze", $reads);
        }
        foreach (['DELETE FROM t WHERE a>0 RETURNING a,b', 'UPDATE t SET c=c+10 WHERE b>0 RETURNING a,b,c', 'UPDATE t SET b=9 WHERE a IN(1,2,3) RETURNING a,c', 'DELETE FROM t WHERE b IN(2,4) RETURNING a,b'] as $write) {
            $d = new SQLite3(':memory:');
            $d->exec("CREATE TABLE t$table; CREATE INDEX $index; INSERT INTO t $rows");
            show($d, "$table $index", [$write]);
        }
    }
}
