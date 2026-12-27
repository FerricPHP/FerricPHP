<?php // Of two collations of one value only the outer one counts, so the inner one may be unknown.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a, b)', "insert into t values('b', 1), ('A', 2)", "select a from t order by (a collate utf8mb4_bin) collate nocase", 'select a from t order by a collate utf8mb4_bin collate binary',
    "update t set a = v.x from (select rowid as id, ('c' collate utf8mb4_general_ci) collate binary as x from t where b = 1) as v where t.rowid = v.id and t.a is not v.x collate binary", 'select a, b from t',
    "select b from t where ('C' collate utf8mb4_bin) collate nocase = a", 'select a from t order by (a collate nocase) collate utf8mb4_bin', "select b from t where a = 'c' collate utf8mb4_bin", 'select max(a collate utf8mb4_bin) from t',
    'select a from t group by (a collate utf8mb4_bin) collate nocase', "delete from t where (a collate other) collate nocase = 'C'", 'select a from t');
