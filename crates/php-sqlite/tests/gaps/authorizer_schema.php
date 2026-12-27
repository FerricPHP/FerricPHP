<?php // The authorizer is asked about the rows of sqlite_master a statement writes, and a denial holds.
$d = new SQLite3(':memory:');
$d->exec('create table p(a, b)');
$seen = [];
$d->setAuthorizer(function (...$a) use (&$seen) { $seen[] = json_encode($a); return SQLite3::OK; });
foreach (['create table u(a, b)', 'create table if not exists u(a)', 'create temp table tt(a)', 'create index i on u(a, b)', 'create index if not exists i on u(b)', 'create view v as select 1', 'create trigger tr after insert on u begin select 1; end', 'drop trigger tr', 'drop index i', 'drop view v', 'explain create table zz(a)'] as $q) {
    $seen = [];
    $d->exec($q);
    echo $q, "\n  ", implode("\n  ", $seen), "\n";
}
$d->setAuthorizer(fn($action, $a, $b) => $action === SQLite3::UPDATE && $a === 'sqlite_master' && $b === 'sql' ? SQLite3::DENY : SQLite3::OK);
foreach (['create table no(a)', 'create view no as select 1', 'alter table u add c', 'create index yes on u(a)', 'drop table p'] as $q) {
    echo $q, ': ', @$d->exec($q) ? 'ok' : $d->lastErrorMsg(), "\n";
}
