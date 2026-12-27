<?php // The name of a constraint and of its columns in single quotes, with a quote in them.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "create table t(id integer primary key autoincrement, 'single_''quotes' integer, \"double_\"\"quotes\" integer, `tick_``quotes` integer, [bracket_[quotes] integer, foo integer, bar integer, constraint 'single_''quotes_idx' unique ('single_''quotes')\nconstraint \"double_\"\"quotes_idx\" unique (\"double_\"\"quotes\"), constraint `tick_``quotes_idx` unique (`tick_``quotes`)\nCONSTRAINT [bracket_[quotes_idx] UNIQUE ([bracket_[quotes]), constraint both unique(foo, 'bar'))",
    "select sql from sqlite_schema where name = 't'", 'pragma index_list(t)', 'pragma index_info(sqlite_autoindex_t_1)', 'pragma index_info(sqlite_autoindex_t_2)', 'pragma index_xinfo(sqlite_autoindex_t_5)', 'pragma table_info(t)',
    "insert into t('single_''quotes', foo, bar) values(1, 2, 3)", "insert into t('single_''quotes') values(1)", "insert into t(foo, bar) values(2, 3)", "create unique index 'i''x' on t('foo')", "select name, sql from sqlite_schema where name like 'i%'", "pragma index_info('i''x')",
    "create table k(a int, 'b''c' int, constraint 'f''k' foreign key('b''c') references t('single_''quotes'))", 'pragma foreign_key_list(k)', "select sql from sqlite_schema where name = 'k'");
