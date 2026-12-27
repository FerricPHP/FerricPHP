<?php
// The authorizer is asked about what views, triggers, subqueries and WITH use, and IGNORE hides it there too.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
$d->enableExceptions(true);
$d->exec("create table users(id integer primary key, name, secret); insert into users values(1, 'a', 's1'), (2, 'b', 's2')");
$d->exec('create view shown as select id, name, secret from users');
$d->exec('create table log(what); create table plain(k integer primary key, a, b); insert into plain values(1, 2, 3)');
$hidden = 0;
$rule = function ($action, $a, $b) use (&$hidden) {
    if ($action === SQLite3::READ && $b === 'secret') { $hidden++; return SQLite3::IGNORE; }
    if ($action === SQLite3::FUNCTION && $b === 'hex') return SQLite3::IGNORE;
    if ($action === SQLite3::FUNCTION && $b === 'random') return SQLite3::DENY;
    if ($action === SQLite3::UPDATE && ($b === 'b' || $b === 'k')) return SQLite3::IGNORE;
    if ($action === SQLite3::INSERT && $a === 'log') return SQLite3::IGNORE;
    return SQLite3::OK;
};
$d->setAuthorizer($rule);
$all = function (string $sql) use ($d, &$hidden) {
    $hidden = 0;
    echo $sql, "\n";
    try {
        $r = $d->query($sql);
        while ($row = $r->fetchArray(SQLITE3_ASSOC)) echo '  ', json_encode($row), "\n";
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
    echo $hidden ? "  hidden\n" : '';
};
$all('select * from users');
$all('select u.* from users as u where u.id = 1');
$all('select * from shown');
$all('select name, (select secret from users where id = 1) as x from users');
$all('with w as (select id, secret from users) select * from w');
$all("select id from users where secret = 's1'");
$all("select id from users where name = 'a' and secret is null");
$all('select name from users order by secret desc, id');
$all("select id, hex(name) as h from users");
$all('select random()');
$all("insert into log values('x')");
$d->setAuthorizer(null);
$all('select count(*) as n from log');
$d->setAuthorizer($rule);
$all('update plain set a = 5, b = 6');
$all('update plain set k = 7 where a = 5');
$all("delete from users where secret = 's1'");
$d->setAuthorizer(null);
$all('select * from plain');
$all('select count(*) as n from users');
