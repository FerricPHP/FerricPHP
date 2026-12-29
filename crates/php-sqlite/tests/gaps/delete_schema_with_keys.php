<?php // DELETE FROM sqlite_master in a file with foreign keys on, as Laravel's dropAllViews() does.
require __DIR__ . '/ask.php';
chdir($argv[1]);
$d = new PDO('sqlite:a.db');
ask($d, 'pragma foreign_keys = 1', 'create table p(a integer primary key)', 'create table c(a references p)', 'insert into p values(1)', 'insert into c values(1)', 'create view v as select 1', 'create view w as select a from c', 'pragma writable_schema = 1', "delete from sqlite_master where type = 'view'", 'select name from sqlite_master order by 1', "delete from sqlite_master where type in ('table', 'index', 'trigger')", 'select count(*) from sqlite_master', 'pragma writable_schema = 0', 'pragma foreign_keys', 'vacuum', 'create table p(b)', 'select name from sqlite_master');
echo 'changes: ', $d->exec('insert into p values(1), (2)'), "\n";
