<?php // What a function of the application gets and returns keeps its bytes and is text.
require __DIR__ . '/ask.php';
$d = PDO::connect('sqlite::memory:');
$d->createFunction('latin', fn($a) => 'é' === $a ? "\xe9" : bin2hex($a), 1);
$d->createAggregate('joined', fn($c, $n, $a) => $c . $a, fn($c) => $c);
ask($d, "select hex(latin('é')), typeof(latin('é'))", "select latin(cast(x'ff' as text))", "select hex(joined(a)) from (select cast(x'e9' as text) as a)");
