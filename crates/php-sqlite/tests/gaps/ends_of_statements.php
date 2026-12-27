<?php
// SQLite3Stmt::getSQL(): a statement ends with its semicolon, or with the text.
$d = new SQLite3(':memory:'); $d->enableExceptions(true); $d->exec('create table t(a)');
foreach (['select 1', 'select 1;', "select 1; \n", 'select 1; -- two', 'select 1 -- two', 'select 1 /* two */ ; /* three */', "-- one\nselect 1;/* two */", 'select 1; select 2 -- two', "select ';' ; -- ;", 'select 1 -- ;', "select '--';", 'select 1 /* ; */',
    'pragma user_version; -- two', 'pragma user_version -- two', 'pragma table_info(t) -- two', 'pragma table_info(t); -- two', 'create table u(a); -- two', '/* one */ create  index i on t(a) -- two', 'vacuum; -- two', 'vacuum -- two', 'select ? /* two */; -- three', 'select 1; ; select 2', "create trigger r after insert on t begin -- c\n select 1; select 2; end; -- d"] as $q) {
    $s = $d->prepare($q); echo json_encode($q), ' ', json_encode($s->getSQL()), "\n"; $s->close();
}
var_dump($d->exec("insert into t values(1); -- one\n insert into t values(2) /* two */; /* three */ ; insert into t values(3) -- four"), $d->querySingle('select group_concat(a) from t'));
