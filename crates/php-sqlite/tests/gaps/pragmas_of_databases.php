<?php // Which database a pragma answers for, and its name as an argument.
require __DIR__ . '/ask.php';
$d = Pdo\Sqlite::connect('sqlite::memory:');
ask($d, 'create table t(a, b)', 'create temp table t(c)', "attach ':memory:' as x", 'create table x.t(d unique)', "select name from pragma_table_info('t', main)", "select name from pragma_table_info('t', \"main\")", "select name from pragma_table_info('t', 'main')", "select name from pragma_table_info('t')", "select name from pragma_table_info('t', 'temp')", "select name from pragma_table_info('t', 'x')", 'pragma table_info(t)', 'pragma main.table_info(t)', 'pragma x.table_info(t)', 'pragma x.index_list(t)', 'select * from pragma_table_info', "select name, arg, schema from pragma_table_info where arg = 't'", "select m.name, p.name from sqlite_master m, pragma_table_info(m.name) p", "select m.name, p.name from sqlite_master m join pragma_table_info(m.name, 'main') p on p.cid = 0", 'pragma y.table_info(t)', 'pragma table_info = t');
$d->createFunction('substr', fn() => 'mine');
ask($d, "select schema, name from pragma_table_list where name = 't' order by schema", 'pragma x.table_list');
