<?php // auto_vacuum_of_a_file.db, which SQLite wrote, has auto_vacuum = FULL: it gets smaller when the connection that wrote to it deletes rows.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/auto_vacuum_of_a_file.sqlite';
copy(__DIR__ . '/auto_vacuum_of_a_file.db', $file);
$d = PDO::connect('sqlite:' . $file);
$size = function () use ($file) { clearstatcache(); return filesize($file); };
$before = $size();
ask($d, 'pragma auto_vacuum', "insert into t values(100, 'x')", 'pragma auto_vacuum', 'delete from t where i > 4', 'pragma auto_vacuum', 'pragma freelist_count', 'select i, length(b) from t', 'pragma integrity_check');
echo $size() < $before / 2 ? "smaller\n" : "as large as before\n";
