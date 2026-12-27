<?php // How Laravel's dropAllTables() and dropAllViews() empty a database in memory.
$d = new PDO('sqlite::memory:');
$d->exec('pragma foreign_keys = on');
$all = fn() => print(json_encode($d->query("select type, name from sqlite_master where name not like 'sqlite!_%' escape '!' order by name")->fetchAll(PDO::FETCH_NUM)) . "\n");
$fill = function () use ($d) {
    $d->exec('create table users(id integer primary key autoincrement, name unique)');
    $d->exec('create table posts(id integer primary key, user_id references users(id))');
    $d->exec('create index posts_user on posts(user_id)');
    $d->exec("insert into users(name) values('a'), ('b')");
    $d->exec('insert into posts values(1, 2)');
    $d->exec('create view names as select name from users');
    $d->exec('create trigger gone after delete on posts begin select 1; end');
};
$delete = function (string $types) use ($d) {
    $d->exec('pragma writable_schema = 1');
    $s = $d->prepare("delete from \"main\".sqlite_master where type in ($types)");
    var_dump($s->execute());
    $s = null;
    $d->exec('pragma writable_schema = 0');
    $d->exec('vacuum "main"');
};
try { $d->exec('delete from sqlite_master'); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
$fill(); $all();
$delete("'view'"); $all();
$delete("'table', 'index', 'trigger'"); $all();
$fill(); $all();
echo $d->query('select count(*) from posts')->fetchColumn(), ' ', $d->query('pragma foreign_keys')->fetchColumn(), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
$d->exec('pragma writable_schema = on');
var_dump($d->exec("delete from sqlite_schema where type = 'view'; "));
$s = new SQLite3(':memory:');
$s->exec('create table t(a)');
$s->exec('pragma writable_schema = 1');
var_dump(@$s->exec('delete from sqlite_master'), $s->querySingle('select count(*) from t'));
