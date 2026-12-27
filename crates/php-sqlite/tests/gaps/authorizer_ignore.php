<?php // SQLite3::IGNORE for a column makes it NULL: the application hides it this way.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
$d->exec("create table users(name, secret); insert into users values('a', 'password')");
$d->setAuthorizer(fn($action, $table, $column) => $action === SQLite3::READ && $column === 'secret' ? SQLite3::IGNORE : SQLite3::OK);
echo show($d->querySingle('select name, secret from users', true)), "\n";
echo show($d->querySingle("select count(*) from users where secret = 'password'")), "\n";
