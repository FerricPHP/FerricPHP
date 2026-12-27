<?php // A function of the application takes the place of the built-in one with its name.
require __DIR__ . '/ask.php';
$d = PDO::connect('sqlite::memory:');
$d->createFunction('upper', fn($a) => "my $a", 1);
$d->createFunction('like', fn($p, $s) => "like $p $s", 2);
$d->createFunction('match', fn($p, $s) => "match $p $s", 2);
ask($d, "select upper('a')", "select 'a' like 'b'", "select 'a' match 'b'", "select lower('A')");
