<?php // sqlite_master keeps the text of a CREATE statement: Doctrine reads column comments from it, Phinx rewrites it.
$d = new PDO('sqlite::memory:');
$d->exec("create table t(a integer  default -1, -- the first\n  b text /* the second */, check (a <> 1+2))"); $d->exec('create  index  i on t( a )');
echo implode("\n", $d->query('select sql from sqlite_master')->fetchAll(PDO::FETCH_COLUMN)), "\n";
