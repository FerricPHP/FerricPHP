<?php // The order of rows without ORDER BY is the one of the b-tree that is read, and which one that is SQLite decides by the width of the rows
$tables = ['(a,b)', '(a INT,b INT)', '(a TEXT,b TEXT)', '(a VARCHAR(10),b TEXT)', '(a INTEGER PRIMARY KEY,b INT,c TEXT)', '(id INTEGER PRIMARY KEY,a INT,b INT,c TEXT)', '(id INTEGER PRIMARY KEY,a VARCHAR(255),b TEXT,c TEXT)', '(a INT,b INT,c TEXT,d TEXT)'];
$indexes = ['(a)', '(b)', '(a,b)', '(b,a)', '(a DESC)'];
$queries = ['SELECT a FROM t', 'SELECT b FROM t', 'SELECT a,b FROM t', 'SELECT count(a) FROM t', 'SELECT DISTINCT a FROM t', 'SELECT DISTINCT b FROM t', 'SELECT a FROM t WHERE a<>99', 'SELECT a FROM t WHERE b>=0', 'SELECT a FROM t WHERE a IN(1,2,3)', 'SELECT a FROM t WHERE a>0 OR b>0', 'SELECT a FROM t LIMIT 2', 'SELECT group_concat(a) FROM t', 'SELECT a,count(*) FROM t GROUP BY a', 'SELECT b,max(a) FROM t GROUP BY b', 'SELECT rowid,a FROM t', 'SELECT a FROM t UNION ALL SELECT b FROM t', 'SELECT a FROM (SELECT a FROM t)', 'SELECT x.a,y.b FROM t x JOIN t y ON x.a=y.a', 'SELECT a FROM t WHERE a IN (SELECT b FROM t)'];
foreach ($tables as $table) {
    foreach ($indexes as $index) {
        $d = new SQLite3(':memory:');
        $d->exec("CREATE TABLE t$table; CREATE INDEX i ON t$index; INSERT INTO t(a,b) VALUES(3,2),(1,4),(4,1),(2,3)");
        foreach ($queries as $query) {
            $rows = $d->query($query);
            $all = [];
            while ($row = $rows->fetchArray(SQLITE3_NUM)) {
                $all[] = implode('/', $row);
            }
            echo "$table $index $query: ", implode(' ', $all), "\n";
        }
    }
}
