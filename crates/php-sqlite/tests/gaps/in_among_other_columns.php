<?php // An index of several columns that searches for the values of an IN in one of them and for other conditions in those before and after it
mt_srand(7);
$value = fn($most) => mt_rand(0, 12) == 0 ? 'NULL' : mt_rand(0, $most);
$indexes = ['abc ON t(a, b, c)', 'abc ON t(a, b DESC, c)', 'cab ON t(c DESC, a, b)', 'bca ON t(b, c, a DESC); CREATE INDEX ab ON t(a, b)', 'ab ON t(a, b) WHERE c > 1', 'abd ON t(a, b, d COLLATE NOCASE)'];
$in = ['IN (3,1,5)', 'IN (SELECT x FROM u)', 'IN (SELECT y FROM u WHERE x>1)', "IN ('2',4.0,NULL)", 'IN (2)'];
$ends = ['', ' ORDER BY a', ' ORDER BY b DESC', ' ORDER BY a, b', ' ORDER BY a DESC, b DESC LIMIT 5', ' ORDER BY c'];
foreach ($indexes as $index) {
    foreach (['', 'ANALYZE'] as $analyze) {
        $d = new SQLite3(':memory:');
        $d->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a INT, b INT, c INT, d TEXT); CREATE INDEX $index; CREATE TABLE u(x, y TEXT); INSERT INTO u VALUES (1, '4'), (3, '2'), (3, NULL), (NULL, '3'), ('2', '9')");
        $d->exec('BEGIN');
        for ($i = 0; $i < 150; $i++) $d->exec("INSERT INTO t(a, b, c, d) VALUES ({$value(6)}, {$value(6)}, {$value(4)}, '" . 'aAbB'[mt_rand(0, 3)] . "')");
        $d->exec('COMMIT');
        if ($analyze) $d->exec($analyze);
        foreach ($in as $values) {
            $wheres = ["a=2 AND b $values", "a $values AND b=2", "a $values AND b>2", "a $values AND b BETWEEN 1 AND 4 AND c>1", "a=1 AND b $values AND c=2", "a $values AND b=3 AND c<3", "b $values AND c=1",
                "b $values AND c=1 AND a>2", "a $values AND b $values", "a $values AND b IN (1,2) AND c=3", "c $values AND a=1", "a $values AND b IS NULL", "a=1 AND b=2 AND d $values", "a $values AND b=2 AND d='a'",
                "a=2 AND b $values OR c=0", "a $values AND b=(SELECT max(x) FROM u)", "a NOT $values AND b=2"];
            foreach ($wheres as $where) {
                echo "$index $analyze $where:";
                foreach ($ends as $end) {
                    $shown = '';
                    $all = $d->query("SELECT id, a, b, c FROM t WHERE $where$end");
                    while ($row = $all->fetchArray(SQLITE3_NUM)) $shown .= ' ' . implode('/', array_map(fn($value) => $value ?? 'N', $row));
                    echo ' ', strlen($shown) > 30 ? substr(md5($shown), 0, 8) : "[$shown]";
                }
                $sums = $d->querySingle("SELECT count(*), sum(t.id), group_concat(t.id) FROM u CROSS JOIN t WHERE t.a=u.x AND t.b $values", true);
                echo ' ', substr(md5(implode('/', $sums)), 0, 8), "\n";
            }
        }
        foreach (['SELECT DISTINCT a FROM t WHERE a IN (1,3) AND b>2', 'SELECT b, count(*) FROM t WHERE a IN (3,1,2) AND b IN (1,2) GROUP BY b', 'SELECT max(b) FROM t WHERE a IN (1,2) AND b<5',
            'SELECT a, max(b), c FROM t WHERE a IN (4,2) AND b<5 GROUP BY a'] as $query) {
            echo "$index $analyze $query:";
            $all = $d->query($query);
            while ($row = $all->fetchArray(SQLITE3_NUM)) echo ' ', implode('/', array_map(fn($value) => $value ?? 'N', $row));
            echo "\n";
        }
        foreach (['UPDATE t SET c=c+1 WHERE a IN (1,2) AND b=3', 'UPDATE t SET b=b+1 WHERE a=1 AND b IN (SELECT x FROM u)', 'DELETE FROM t WHERE a IN (1,4) AND b>3'] as $write) {
            $d->exec($write);
            echo "$index $analyze $write: {$d->changes()} ", md5(implode(' ', $d->querySingle('SELECT group_concat(id||\'/\'||ifnull(a,0)||\'/\'||ifnull(b,0)||\'/\'||ifnull(c,0)) FROM (SELECT * FROM t ORDER BY id)', true))), "\n";
        }
    }
}
