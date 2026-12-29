<?php // What doesn't read the file works on one that is no database, and the first statement that reads it says so.
require __DIR__ . '/ask.php';
file_put_contents("$argv[1]/a.db", str_repeat("this is no database\n", 100));
$d = new PDO("sqlite:$argv[1]/a.db");
ask($d, 'pragma foreign_keys = 1', 'pragma foreign_keys', 'begin', 'select 1', 'select * from t', 'rollback', 'savepoint a', 'release a', 'select 1 + 1', 'select * from sqlite_master', 'pragma user_version', 'pragma table_info(t)', 'create table t(a)', 'insert into t values(1)');
echo md5_file("$argv[1]/a.db") === md5(str_repeat("this is no database\n", 100)) ? 'same' : 'changed', "\n";
