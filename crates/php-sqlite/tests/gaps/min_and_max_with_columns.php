<?php // min() and max() beside columns of the same row: by an index, which gives the first row, and without one
foreach (['', 'i ON t(b)', 'i ON t(b DESC)', 'i ON t(b, a)', 'i ON t(b DESC, a)', 'i ON t(a, b)', 'i ON t(a DESC, b DESC)', 'i ON t(a, b, c)', 'i ON t(b) WHERE b > 1', 'i ON t(b COLLATE NOCASE)'] as $index) {
    foreach (['VALUES(3,2,5),(1,4,1),(4,1,3),(2,3,2),(1,2,4),(3,4,0),(NULL,1,6),(2,NULL,7)', 'VALUES(3,NULL,5),(1,NULL,1)', "VALUES('b','x',1),('A','X',2),('a','Y',3),('B','y',4)", 'SELECT 1,1,1 WHERE 0'] as $n => $rows) {
        $d = new SQLite3(':memory:');
        $d->exec('CREATE TABLE t(a, b, c)' . ($index ? "; CREATE INDEX $index" : '') . "; INSERT INTO t $rows");
        foreach (['min(b),a', 'max(b),a', 'a,c,min(b)', 'max(b)+1,a||c', 'min(b),rowid', 'max(b),*', 'a,max(c)', 'min(b),max(b),a', 'min(b),count(*),a', 'a'] as $what) {
            foreach (['', ' WHERE a=1', ' WHERE a>1', ' WHERE c>2', ' WHERE b>1', ' HAVING min(b)>0', ' LIMIT 1 OFFSET 1', ' ORDER BY a'] as $end) {
                if ($what === 'a' && $end !== ' ORDER BY a') continue;
                $r = @$d->querySingle("SELECT $what FROM t$end", true);
                echo "$index $n $what$end: ", $r === false ? $d->lastErrorMsg() : json_encode(array_values($r)), "\n";
            }
        }
        foreach (['SELECT x.a,(SELECT max(b) FROM t WHERE a=x.a),(SELECT a FROM (SELECT min(b),a FROM t WHERE c<>x.c)) FROM t x ORDER BY x.rowid', 'SELECT max(b),a FROM t UNION ALL SELECT min(b),a FROM t', 'SELECT * FROM (SELECT max(b) m,a FROM t) JOIN t ON t.b=m ORDER BY c'] as $query) {
            $rows = @$d->query($query);
            $all = [];
            while ($rows && $row = $rows->fetchArray(SQLITE3_NUM)) $all[] = $row;
            echo "$index $n $query: ", $rows ? json_encode($all) : $d->lastErrorMsg(), "\n";
        }
    }
}
