<?php // The pragma functions for an attached database.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "attach ':memory:' as x", 'create table t(main_column)', 'create table x.t(a, b unique)', "select name from pragma_table_info('t', 'x')", "select name from pragma_table_xinfo('t', 'x')", "select name from pragma_index_list('t', 'x')", "select name from pragma_table_info('t', 'main')");
