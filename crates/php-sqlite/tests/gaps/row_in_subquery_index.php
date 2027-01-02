<?php // (a, b) IN (SELECT ...) searches with an index that has one of the columns, or several, and the rows come in its order
$d = new SQLite3(':memory:');
foreach (['CREATE TABLE t(id INTEGER PRIMARY KEY, a INT, b INT, c TEXT, d)', 'CREATE INDEX tab ON t(a, b)', 'CREATE INDEX tc ON t(c COLLATE NOCASE)', 'CREATE INDEX tda ON t(d, a)',
    'CREATE TABLE u(x INT, y INT, z TEXT, w)', 'CREATE TABLE v(k TEXT, n INT, m INT, PRIMARY KEY(k, n)) WITHOUT ROWID',
    'CREATE TABLE e(p INT, q INT)', 'CREATE INDEX ed ON e(p DESC, q)', 'CREATE TABLE f(g INT, h INT)', 'CREATE INDEX fg ON f(g, h DESC) WHERE g > 2'] as $sql) $d->exec($sql);
mt_srand(5);
$number = fn($most) => mt_rand(0, 12) == 0 ? 'NULL' : mt_rand(0, $most);
$text = fn() => mt_rand(0, 9) == 0 ? 'NULL' : "'" . ['a', 'A', 'b', 'B', '1', '1.0', '2', 'c'][mt_rand(0, 7)] . "'";
$any = fn() => mt_rand(0, 1) ? $text() : $number(9);
$d->exec('BEGIN');
for ($i = 0; $i < 100; $i++) {
    $d->exec("INSERT INTO t(a, b, c, d) VALUES({$number(9)}, {$number(9)}, {$text()}, {$any()})");
    if ($i < 20) $d->exec("INSERT INTO u VALUES({$number(9)}, {$number(9)}, {$text()}, {$any()})");
    $d->exec("INSERT OR IGNORE INTO v VALUES(ifnull({$text()}, 'n'), ifnull({$number(20)}, -1), {$number(5)})");
    $d->exec("INSERT INTO e VALUES({$number(9)}, {$number(9)})");
    $d->exec("INSERT INTO f VALUES({$number(9)}, {$number(9)})");
}
$d->exec('COMMIT');
$queries = ['SELECT x,y FROM u', 'SELECT y,x FROM u WHERE x<4', 'SELECT x,x FROM u LIMIT 5', 'SELECT x,z FROM u', 'SELECT z,x FROM u', 'SELECT w,w FROM u', 'VALUES(1,2)', 'VALUES(3,4),(1,2),(0,1),(3,4)',
    'SELECT 1,2 UNION ALL SELECT 3,4', 'SELECT x,max(y) FROM u GROUP BY x', 'SELECT x,row_number() OVER (ORDER BY y) FROM u', 'SELECT DISTINCT x,y FROM u ORDER BY y DESC'];
$rows = ['t' => ['a,b', 'b,a', 'a,c', 'c,a', 'd,a', 'a,d', 'id,a', 'a,id', 'rowid,b', '+c,d', 'b,c', '+a,b', 'a,a', 'c COLLATE NOCASE,a'], 'v' => ['k,n', 'n,k', 'n,m'], 'e' => ['p,q', 'q,p'], 'f' => ['g,h', 'h,g']];
$rest = ['', ' OR 0', ' ORDER BY 1', ' ORDER BY 1 DESC LIMIT 7'];
foreach (['', 'ANALYZE'] as $analyze) {
    $d->exec($analyze ?: 'SELECT 1');
    foreach ($rows as $table => $lists) {
        foreach ($lists as $list) {
            foreach ($queries as $query) {
                echo "$analyze $table ($list) IN ($query):";
                foreach ($table == 't' ? [...$rest, ' AND a=3', ' AND d=2', ' AND a IN(1,2,3)'] : $rest as $end) {
                    $all = $d->query("SELECT * FROM $table WHERE ($list) IN ($query)$end");
                    $shown = '';
                    while ($row = $all->fetchArray(SQLITE3_NUM)) $shown .= ' ' . implode('/', array_map(fn($value) => $value ?? 'N', $row));
                    echo ' ', strlen($shown) > 40 ? substr(md5($shown), 0, 8) : "[$shown]";
                }
                echo "\n";
            }
        }
    }
}
foreach (['UPDATE t SET d=99 WHERE (a,b) IN (SELECT x,y FROM u)', 'DELETE FROM t WHERE (a,c) IN (SELECT x,z FROM u)', 'UPDATE OR REPLACE v SET n=n+1 WHERE (k,n) IN (SELECT z,x FROM u)',
    'DELETE FROM v WHERE (k,n) IN (SELECT z,x FROM u)', 'DELETE FROM t WHERE (a,b) IN (SELECT a,max(b) FROM t GROUP BY a)'] as $write) {
    $d->exec($write);
    echo "$write: {$d->changes()}\n";
    foreach (['t', 'v'] as $table) {
        $all = $d->query("SELECT * FROM $table");
        while ($row = $all->fetchArray(SQLITE3_NUM)) echo implode('/', $row), ' ';
        echo "\n";
    }
}
