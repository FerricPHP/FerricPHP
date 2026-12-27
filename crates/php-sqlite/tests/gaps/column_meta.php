<?php // PDOStatement::getColumnMeta() for the rowid and for subqueries.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec("create table t(id integer primary key, a varchar(10)); insert into t values(1, 'x')");
foreach (['select rowid, a from t', 'select (select a from t) as s'] as $q) {
    $s = $d->query($q);
    for ($i = 0; $i < $s->columnCount(); $i++) try { echo json_encode($s->getColumnMeta($i)), "\n"; } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
}
