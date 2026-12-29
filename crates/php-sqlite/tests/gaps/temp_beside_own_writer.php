<?php // A temporary table can be made while another connection of this process writes to the database.
require __DIR__ . '/ask.php';
$open = fn() => new PDO("sqlite:$argv[1]/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
$a = $open(); $b = $open();
ask($a, 'create table t(a)', 'begin immediate', 'insert into t values(1)');
ask($b, 'create temp table u(a)', 'insert into u values(2)', 'select * from u');
ask($a, 'commit');
