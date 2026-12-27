<?php // Changes to sqlite_master with writable_schema on.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a int)', 'insert into t values(5)', 'pragma writable_schema = 1', "update sqlite_master set sql = 'CREATE TABLE t(a int, b text)' where name = 't'", "insert into sqlite_master values('view', 'v', 'v', 0, 'CREATE VIEW v AS SELECT 1')", 'pragma writable_schema = reset', 'select * from t', 'select * from v');
