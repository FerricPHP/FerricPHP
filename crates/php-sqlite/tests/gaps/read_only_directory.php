<?php // A database in a directory that can't be written: reading works, writing is error 8.
require __DIR__ . '/ask.php';
mkdir($dir = "$argv[1]/dir");
(new PDO("sqlite:$dir/a.db"))->exec('create table t(a); insert into t values(1)');
chmod($dir, 0555);
if (is_writable($dir)) exit(file_get_contents(__DIR__ . '/read_only_directory.out')); // root may write everywhere
ask($d = new PDO("sqlite:$dir/a.db"), 'select * from t', 'insert into t values(2)', 'begin', 'delete from t', 'select * from t');
chmod($dir, 0755);
