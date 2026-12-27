<?php // FTS3 and FTS4 tables.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create virtual table f using fts3(a)', "insert into f values('hello world'), ('other')", "select a from f where f match 'hello'",
    'create virtual table g using fts4(a, b, tokenize=porter)', "insert into g values('running dogs', 'x')", "select a, snippet(g) from g where g match 'run'", 'drop table f');
