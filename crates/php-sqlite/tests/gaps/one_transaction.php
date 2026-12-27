<?php // A statement that changes the schema is one transaction with the text kept for it, also beside other statements and when it fails.
$f = $argv[1] . '/one.db';
$d = new SQLite3($f);
$d->exec('pragma journal_mode = wal; create table t(id integer primary key, a); insert into t(a) values (3), (1), (2)');
// The frames of the log that end a transaction (those with the size of the database).
$ends = function () use ($f) {
    $log = file_get_contents("$f-wal");
    for ($n = 0, $at = 32; $at < strlen($log); $at += 24 + 4096) $n += unpack('N', $log, $at + 4)[1] > 0;
    return $n;
};
$run = function (string $sql) use ($d, $ends) {
    $before = $ends();
    $done = @$d->exec($sql);
    echo $sql, ': ', $done ? 'ok' : $d->lastErrorCode() . ' ' . $d->lastErrorMsg(), ', transactions: ', $ends() - $before, "\n";
};
foreach (['create  index i on t(a  desc)', 'create index if not exists  i on t(a)', 'create  view v as select a  from t', 'create trigger tr after insert on t begin select  1; end', 'alter table t add column c  int', 'alter table t rename column c to  d', 'alter table t rename to  u', 'alter table u drop column  d',
    'begin; create  index j on u(a  ); create  index k on u(id  ); commit', 'begin; create  index l on u(a  ); rollback', 'savepoint s; create  index l on u(a  ); rollback to s; create  index m on u(a  ); release s',
    'insert into u(a) values (1)', 'create unique  index n on u(a)', 'create  index n on nosuch(a)', 'delete from u where id = 4', 'create unique  index n on u(a)'] as $sql) $run($sql);
echo 'changes: ', $d->changes(), ', last id: ', $d->lastInsertRowID(), "\n";
// A query that isn't at its end goes on.
$r = $d->query('select a from u order by id');
echo $r->fetchArray(SQLITE3_NUM)[0], "\n";
$run('create  index o on u(a  )');
while ($row = $r->fetchArray(SQLITE3_NUM)) echo $row[0], "\n";
$run('create  index p on u(a  )');
// In a function a query calls.
$d->createFunction('f', function ($v) use ($run) { if ($v == 1) $run('create  index q on u(a  )'); return $v; });
echo $d->querySingle('select count(f(a)) from u'), "\n";
// Prepared, and run after another change of the schema.
$s = $d->prepare('create  index r on u(a  )');
$run('create table w(x)');
echo gettype($s->execute()), "\n";
$s->reset();
echo gettype(@$s->execute()), ' ', $d->lastErrorMsg(), "\n";
$s->close();
// Beside a write that isn't at its end, which not every engine allows: no transaction stays open.
$d->createFunction('g', function ($v) use ($d) { @$d->exec('create  index x on u(a  )'); return $v; });
foreach (['insert into w values (8), (9) returning x', 'insert into w select g(id) from u returning x', 'update w set x = g(x) returning x'] as $sql) {
    $r = $d->query($sql);
    echo $r->fetchArray(SQLITE3_NUM)[0], "\n";
    @$d->exec('create  index y on u(a  )');
    $s = $d->prepare('create  view  z as select  1');
    @$s->execute();
    while ($r->fetchArray(SQLITE3_NUM));
    $s->close();
    $run('begin');
    $run('commit');
    foreach (['index if exists x', 'index if exists y', 'view if exists z'] as $made) $d->exec("drop $made");
}
$run('create  index s on u(a  )');
$r = $d->query("select name, sql from sqlite_master order by name");
while ($row = $r->fetchArray(SQLITE3_NUM)) echo implode(': ', $row), "\n";
echo $d->querySingle('pragma integrity_check'), "\n";
