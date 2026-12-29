<?php // R*Tree tables: OR FAIL keeps the rows before the one that fails, OR ROLLBACK ends the transaction, and the clause of a statement goes before that of its trigger.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create virtual table r using rtree(id, x0, x1)', 'insert into r values(1, 1, 2)', 'insert or fail into r values(2, 1, 2), (1, 5, 6), (3, 1, 2)', 'select * from r', 'begin', 'insert into r values(7, 1, 2)', 'insert or rollback into r values(8, 1, 2), (1, 5, 6)', 'select * from r', 'commit',
    'create table t(a)', 'create trigger t1 after insert on t begin insert or ignore into r values(new.a, 3, 4); end', 'insert into t values(1)', 'insert or replace into t values(1)', 'select * from r');
