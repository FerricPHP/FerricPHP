<?php // Column names of a constraint's index keep their case.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(StudentId, CourseId, unique(StudentId, CourseId))', 'pragma index_info(sqlite_autoindex_t_1)', 'select name from pragma_index_xinfo(\'sqlite_autoindex_t_1\')');
