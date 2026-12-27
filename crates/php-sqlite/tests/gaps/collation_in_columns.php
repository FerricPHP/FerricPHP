<?php // Collations of the application in the columns of tables: constraints, indexes, comparisons, another connection, ALTER TABLE.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/collation_in_columns.sqlite';
@unlink($file);
$open = function () use ($file) {
    $d = PDO::connect('sqlite:' . $file);
    $d->createCollation('NOCASE_UTF8', fn($a, $b) => strcmp(mb_strtolower($a), mb_strtolower($b)));
    $d->createCollation('backwards', fn($a, $b) => strcmp($b, $a));
    return $d;
};
if (!function_exists('mb_strtolower')) {
    function mb_strtolower($s) { return strtr(strtolower($s), ['Ä' => 'ä', 'É' => 'é']); }
}
$d = $open();
ask($d, 'create table t(id integer primary key, a varchar(20) COLLATE NOCASE_UTF8 unique, b text not null collate "backwards" default \'x\', n int)', "insert into t(a, b, n) values('Ärger', 'a', 1), ('zoo', 'b', 2), ('élan', 'c', 3), (null, 'd', 4), ('ZEBRA', 'e', 5)", "insert into t(a) values('ÄRGER')", "insert or ignore into t(a) values('Zoo')", "insert or replace into t(id, a) values(9, 'ZOO')",
    "select * from t where a = 'ÄRGER'", "select id, a from t where a > 'F'", 'select id, a from t order by a', 'select id, b from t order by b', 'select min(b), max(b), min(a), max(a) from t', "select id from t where a in ('ZOO', 'ÉLAN') order by id", "select id from t where a = 'ZOO' collate binary", "select id from t where a = 'zoo' collate nocase",
    'create index i on t(b, a)', "select b, a from t where b < 'c' order by b, a", "insert into t(a, b) values('eins', 'x') on conflict(a) do nothing", "insert into t(a, b) values('EINS', 'y') on conflict(a) do update set b = excluded.b || t.b", "select a, b from t where a = 'Eins'", 'create table u(x collate nocase_utf8, primary key(x collate nocase_utf8))', "insert into u values('ZOO'), ('ärger')", "insert into u values('zoo')",
    'select t.id, u.x from t join u on t.a = u.x order by t.id', 'select count(*) from t where a in (select x from u)', 'select x from u union select a from t where id = 1', 'select count(*), min(a) from t group by a order by 2', 'pragma integrity_check', 'select name, sql from sqlite_schema order by name');
$d = $open();
echo "-- opened again\n";
ask($d, "select id, a from t where a = 'ELAN' or a = 'ÉLAN'", "insert into t(a) values('Élan')", 'alter table t rename to t2', "insert into t2(a) values('ÉLAN')", 'alter table t2 rename column a to name', 'alter table t2 add column more text', "insert into t2(name) values('ÉLAN')", 'alter table t2 drop column n', "insert into t2(name) values('ÉLAN')", "update t2 set name = 'ZOO' where name = 'élan'", "delete from t2 where name = 'ÉLAN'", 'select id, name, b from t2 order by name', 'pragma integrity_check', 'select name, sql from sqlite_schema order by name', 'vacuum', 'pragma integrity_check');
$d->beginTransaction();
ask($d, 'create temp table v(a collate backwards primary key)', "insert into v values('a'), ('c'), ('b')", "insert into v values('c')", 'select a from v order by a', 'create table w(a collate nocase_utf8 unique)', "insert into w values('Ä')", "insert into w values('ä')");
$d->rollBack();
ask($d, 'select count(*) from w', 'create table x(a collate de)', 'create table x(a collate nope unique)', 'create table x(a, unique(a collate nope))', 'alter table u add column y collate nope');
echo "-- without the collations\n";
$d = null;
$d = new PDO('sqlite:' . $file);
ask($d, 'select id from t2 order by id', "select id from t2 where name = 'x'", 'select id from t2 order by name', "insert into t2(name) values('x')", 'delete from t2');
$l = new SQLite3($file);
$l->createCollation('nocase_utf8', fn($a, $b) => strcmp(mb_strtolower($a), mb_strtolower($b)));
echo json_encode($l->querySingle("select name from t2 where name = 'ÄRGER'")), "\n";
$l->close();
unlink($file);
