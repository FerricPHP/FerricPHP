<?php // Databases attached under names that aren't plain words.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
foreach (['my-db', 'a.b', 'select', '1'] as $n) ask($d, "attach ':memory:' as \"$n\"", "create table \"$n\".t(a)", "insert into \"$n\".t values(1)", "select * from \"$n\".t", "detach \"$n\"");
