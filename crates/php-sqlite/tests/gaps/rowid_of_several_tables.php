<?php // rowid, oid and _rowid_ in queries of several tables, of views, and of tables that have none
$d = new SQLite3(':memory:');
$d->exec("CREATE TABLE w(a PRIMARY KEY, b) WITHOUT ROWID; CREATE TABLE r(c, e); CREATE TABLE s(f); CREATE VIEW v AS SELECT c FROM r;
  INSERT INTO w VALUES(5, 6), (7, 8); INSERT INTO r VALUES(1, 2), (3, 4); INSERT INTO s VALUES(9), (1); CREATE VIRTUAL TABLE ft USING fts5(x); INSERT INTO ft VALUES('q')");
foreach ([
    "SELECT rowid FROM w",
    "SELECT w.rowid FROM w",
    "SELECT rowid,a,c FROM w,r",
    "SELECT rowid,a,c FROM r,w",
    "SELECT rowid FROM r,s",
    "SELECT r.rowid,s.rowid FROM r,s",
    "SELECT rowid FROM r,v",
    "SELECT rowid FROM v,r",
    "SELECT rowid FROM v",
    "SELECT v.rowid FROM v",
    "SELECT rowid FROM (SELECT 1),r",
    "SELECT rowid FROM r,(SELECT 1)",
    "WITH x AS (SELECT 1) SELECT rowid FROM x,r",
    "WITH x AS (SELECT 1) SELECT rowid FROM x",
    "WITH x AS (SELECT 1) SELECT x.rowid FROM x",
    "SELECT c FROM r WHERE rowid IN (SELECT rowid FROM w)",
    "SELECT c,(SELECT rowid FROM w LIMIT 1) FROM r",
    "SELECT c,(SELECT w.rowid FROM w LIMIT 1) FROM r",
    "SELECT c,(SELECT w.rowid FROM w LIMIT 1) FROM r AS w",
    "SELECT f,(SELECT rowid FROM r AS x,r LIMIT 1) FROM s",
    "SELECT f,(SELECT rowid FROM v LIMIT 1) FROM s",
    "SELECT f,(SELECT rowid FROM (SELECT 1) LIMIT 1) FROM s",
    "SELECT rowid FROM ft,w",
    "SELECT rowid FROM ft,r",
    "SELECT oid,_rowid_ FROM w,s",
    "SELECT rowid FROM r JOIN s ON rowid=1",
    "SELECT rowid FROM r LEFT JOIN w ON rowid=a",
    "SELECT rowid FROM pragma_table_info('r'),w",
    "SELECT rowid FROM json_each('[1,2]')",
    "SELECT rowid FROM json_each('[1,2]'),r",
    "SELECT \"rowid\" FROM w",
    "SELECT \"rowid\" FROM r,s",
    "SELECT rowid FROM r NATURAL JOIN r AS q",
    "SELECT 1 FROM r ORDER BY w.rowid",
    "SELECT rowid FROM (r JOIN w)",
    "SELECT rowid FROM (w JOIN r)",
    "SELECT rowid FROM (r JOIN s)",
    "SELECT count(rowid) FROM w,r",
    "UPDATE w SET b=rowid",
    "DELETE FROM w WHERE rowid=1",
    "UPDATE w SET b=rowid FROM r",
    "SELECT b FROM w",
    "UPDATE r SET e=rowid FROM w",
    "SELECT * FROM r",
    "INSERT INTO w VALUES(1,2) RETURNING rowid",
    "INSERT INTO w(rowid,a) VALUES(1,2)",
    "SELECT r.rowid FROM main.r, w",
    "SELECT main.w.rowid FROM w",
    "CREATE VIEW vv AS SELECT rowid FROM w",
    "SELECT * FROM vv",
    "CREATE INDEX ii ON w(rowid)",
    "CREATE INDEX ij ON r(rowid)",
] as $q) {
    echo "$q: ";
    $r = null;
    $r = @$d->query($q);
    if (!$r) { echo $d->lastErrorMsg(), "\n"; continue; }
    $o = [];
    for ($i = 0; $i < $r->numColumns(); $i++) echo $r->columnName($i), $i + 1 < $r->numColumns() ? ', ' : ': ';
    while ($r->numColumns() && $x = $r->fetchArray(SQLITE3_NUM)) $o[] = implode(',', array_map('json_encode', $x));
    sort($o);
    echo implode(' ', $o), "\n";
}
