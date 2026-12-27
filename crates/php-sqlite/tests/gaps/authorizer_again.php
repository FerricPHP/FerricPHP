<?php // The authorizer is asked again about a prepared statement once the schema changed, not when it is set.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
$d->enableExceptions(true);
$d->exec("create table t(id integer primary key, name); insert into t values(1, 'a'), (2, 'b')");
$run = function (string $what, SQLite3Stmt $s) {
    echo $what, "\n";
    try {
        $r = $s->execute();
        while ($row = $r->fetchArray(SQLITE3_ASSOC)) echo '  ', json_encode($row), "\n";
        $r->finalize();
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
};
$all = $d->prepare('select * from t where id = ?');
$all->bindValue(1, 2, SQLITE3_INTEGER);
$name = $d->prepare('select name from t');
$run('before', $all);
$d->setAuthorizer(fn($action, $a, $b) => $action !== SQLite3::READ || $a !== 't' ? SQLite3::OK : match ($b) { 'name', 'late' => SQLite3::IGNORE, 'never' => SQLite3::DENY, default => SQLite3::OK });
$run('only set', $all);
$run('only set', $name);
$d->exec('create table other(a)');
$run('ignored', $all);
$run('ignored', $name);
$d->exec("alter table t add column late default 'x'");
$run('a new column', $all);
$d->exec("alter table t add column never default 'y'");
$run('a column that is denied', $all);
$run('the other one', $name);
$d->setAuthorizer(null);
$run('removed', $all);
$d->exec('drop table other');
$run('without', $all);
$run('without', $name);
// A statement whose conditions are long is asked about too.
$d->setAuthorizer(fn($action) => $action === SQLite3::CREATE_TABLE ? SQLite3::DENY : SQLite3::OK);
try {
    $d->exec('create table long(a check(' . implode(' or ', array_fill(0, 200, 'a = 1')) . '))');
    echo "made\n";
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
$d = Pdo\Sqlite::connect('sqlite::memory:');
$d->exec("create table t(id integer primary key, name); insert into t values(1, 'a')");
$name = $d->prepare('select name from t where id = ?');
$ask = function (string $what) use ($name) {
    echo $what, "\n";
    try {
        $name->execute([1]);
        echo '  ', json_encode($name->fetchAll(PDO::FETCH_ASSOC)), "\n";
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
};
$ask('before');
foreach (['IGNORE' => Pdo\Sqlite::IGNORE, 'DENY' => Pdo\Sqlite::DENY, 'OK' => Pdo\Sqlite::OK] as $what => $answer) {
    $d->setAuthorizer(fn($action, $a, $b) => $action === 20 /* SQLITE_READ */ && $a === 't' && $b === 'name' ? $answer : Pdo\Sqlite::OK);
    $ask("$what set");
    $d->exec("create temp table other$answer(a)");
    $ask("$what asked");
}
