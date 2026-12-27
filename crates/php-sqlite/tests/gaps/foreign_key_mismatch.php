<?php // A foreign key without a matching key is an SQL error, not a violated constraint.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'pragma foreign_keys = on', 'create table p(id integer primary key, x)', 'create table c(a references p(x))', 'insert into c values(1)', 'pragma foreign_key_check', 'create table n(a references missing(b))', 'insert into n values(1)');
