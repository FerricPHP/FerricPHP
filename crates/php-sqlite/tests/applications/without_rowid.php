<?php // WITHOUT ROWID tables can be changed, not only filled.
$d = new PDO('sqlite::memory:'); $d->exec('create table t(k text primary key, v) without rowid');
foreach (["insert into t values('a', 1), ('b', 2)", "update t set v = 3 where k = 'a'", "delete from t where k = 'b'", "replace into t values('a', 4)", "insert into t values('a', 5) on conflict(k) do update set v = v + excluded.v", 'create index i on t(v)', "insert into t values('a', 6)"] as $q) {
    try { echo $d->exec($q), ' '; } catch (PDOException $e) { echo $e->getMessage(), ' '; } echo json_encode($d->query('select * from t')->fetchAll(PDO::FETCH_NUM)), "\n";
}
