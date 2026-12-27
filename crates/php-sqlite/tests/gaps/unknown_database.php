<?php
// Statements that name a database that isn't there.
$d = new SQLite3(':memory:'); $d->enableExceptions(true); $d->exec('create table t(a); create view v as select 1');
function ask(SQLite3 $d, string ...$all): void {
    foreach ($all as $q) {
        try { $s = $d->prepare($q); echo $s->readOnly() ? 'reads  ' : 'writes ', $s->getSQL(), ': ', $s->execute() ? 'ok' : 'false', "\n"; }
        catch (SQLite3Exception $e) { echo "$q: ", $e->getCode(), ' ', $e->getMessage(), "\n"; }
    }
}
echo "== drop, if exists\n";
ask($d, 'drop table if exists x.t', 'DROP INDEX IF EXISTS x.i;', 'drop view if exists x.v', 'drop trigger if exists x.r', 'drop table if exists "a b"."c d"', 'drop table if exists [x].`t`',
    '/* one */ drop table if exists x.t -- two', 'drop table if exists x.sqlite_master', 'drop table if exists x', 'drop table if exists main.nosuch', 'drop view if exists x.t; drop table t');
var_dump($d->exec("drop table if exists x.t; create table made(a); drop index if exists x.i; insert into made values(1)"), $d->querySingle('select count(*) from made'), $d->changes(), $d->lastErrorCode());
$s = $d->prepare('drop table if exists o.t'); $s->execute(); $d->exec("attach ':memory:' as o; create table o.t(a)"); $s->execute();
var_dump($d->querySingle('select count(*) from o.sqlite_master'));
echo "== drop\n";
ask($d, 'drop table x.t', 'drop index x.i', 'drop view x.v', 'drop trigger x.r', 'drop table "a b"."c d"', 'explain drop table x.t', 'explain query plan drop view x.v', 'drop table x.sqlite_master',
    'drop table main.nosuch', 'drop index main.nosuch', 'drop view main.nosuch', 'drop trigger main.nosuch', 'drop index temp.nosuch', 'drop index o.nosuch', 'drop table nosuch', 'drop index nosuch', 'drop view nosuch', 'drop trigger nosuch', 'drop view main.t', 'drop table main.v');
echo "== alter\n";
ask($d, 'alter table x.t add column b', 'alter table x.t rename to u', 'alter table x.t rename column a to b', 'alter table x.t drop column a', 'alter table main.nosuch add column b');
echo "== create\n";
ask($d, 'create table x.n(a)', 'create table if not exists x.n(a)', 'create table x.n as select 1', 'create index x.n on t(a)', 'create index if not exists x.n on t(a)', 'create view x.n as select 1', 'create trigger x.n after insert on t begin select 1; end',
    'create temp table x.n(a)', 'create temp table if not exists x.n(a)', 'create temp view x.n as select 1', 'create temp table main.n(a)', 'create temp table o.n(a)', 'create temp view main.n as select 1', 'create temp trigger x.n after insert on t begin select 1; end', 'create temp trigger main.n after insert on t begin select 1; end',
    'create virtual table x.n using nosuch(a)', 'create view n as select * from x.t');
echo "== the rest\n";
ask($d, 'select * from x.t', 'select x.t.a from t', 'select (select 1 from x.t)', 'insert into x.t values(1)', 'update x.t set a=1', 'delete from x.t', 'insert into t select * from x.t', 'with c as (select 1) select * from x.c',
    'reindex x.t', 'analyze x.t', 'analyze x', 'vacuum x', 'detach x', 'pragma x.user_version', "select * from pragma_table_info('t','x')");
echo "== the authorizer isn't asked about what isn't there\n";
$d->setAuthorizer(function (...$a) { echo '  ', json_encode($a), "\n"; return SQLite3::DENY; });
ask($d, 'drop table if exists x.t', 'drop table if exists nosuch', 'drop view if exists x.v', 'drop index if exists x.i', 'drop trigger if exists x.r');
