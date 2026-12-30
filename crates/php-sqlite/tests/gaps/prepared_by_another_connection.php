<?php // Connections that come one after the other, as those of the requests of a php-fpm worker, and prepare the same texts: what one of them compiled is not run by the next one if the file or a setting is another.
require __DIR__ . '/ask.php'; error_reporting(E_ALL & ~E_DEPRECATED);
$file = "$argv[1]/a.db";
const TEXTS = ['select * from t where a < 3', 'select b, upper(b) as u from t order by b collate nocase desc limit 2', "select count(*) from t where b like 'O%'", "insert into t(b) values('new')", "update t set b = b || '.' where a = 1", 'delete from t where a > 2'];
function names(PDOStatement $s): string { $all = []; for ($i = 0; $i < $s->columnCount(); $i++) $all[] = $s->getColumnMeta($i)['name'] ?? '?'; return implode(',', $all); }
function open(string $file, array $o = []): PDO { return new PDO("sqlite:$file", null, null, $o + [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]); }
function run(PDO $d, string $q): string
{
    try {
        $s = $d->prepare($q); $s->execute();
        return names($s) . ' ' . show($s->fetchAll(PDO::FETCH_NUM)) . ' ' . $s->rowCount();
    } catch (PDOException $e) {
        return $e->errorInfo[1] . ' ' . $e->errorInfo[2];
    }
}
// A request: a connection of its own, `$first` for its settings, and the texts.
function request(string $name, ?callable $first = null, array $texts = TEXTS, array $o = []): void
{
    global $file;
    $d = open($file, $o); $first && $first($d);
    echo "$name\n"; foreach ($texts as $q) echo "  $q: ", run($d, $q), "\n";
}
// What `$change` does lies between two requests; the third has what the second left.
function between(string $name, callable $change, array $texts = TEXTS): void { request("-- $name: before", null, $texts); $change(); request('after', null, $texts); request('again', null, $texts); }
$sql = fn(string ...$all) => function () use ($all) { global $file; $d = open($file); foreach ($all as $q) $d->exec($q); };
$other = fn(string ...$all) => function () use ($all) { global $file; process($file, ...$all); };
$sql('pragma synchronous = off', 'create table t(a integer primary key, b)', "insert into t(b) values('one'), ('two')")();

between('nothing', fn() => null);
between('rows', $sql("insert into t(b) values('Oh')", "update t set b = 'ONE' where a = 1"));
between('a column', $sql('alter table t add column c default 7'));
between('a column, by another process', $other('alter table t rename column c to d'));
between('an index, by another process', $other('create index i on t(b collate nocase)'));
between('a table with the columns the other way round', $other('begin', 'alter table t rename to old', 'create table t(b, a integer primary key, d)', 'insert into t select b, a, d from old', 'drop table old', 'commit'));
between('a view instead of the table', $other('alter table t rename to u', "create view t as select 1 as a, 'view' as b"));
between('the table again', $other('drop view t', 'alter table u rename to t'));
between('a trigger', $other("create trigger g after insert on t begin update t set b = 'by g' where a = new.a; end"));
between('none', $other('drop trigger g'));
between('statistics', $sql('analyze'));
between('none', $sql('drop table if exists sqlite_stat1', 'drop table if exists sqlite_stat4'));
between('vacuum', $other('vacuum'));
between('pages of another size', $other('pragma page_size = 8192', 'vacuum'));
between('wal', $other('pragma journal_mode = wal'));
between('no wal', $other('pragma journal_mode = delete'));

echo "== the version is the same, the tables are not\n";
$version = function (string $file): int { return (int) open($file)->query('pragma schema_version')->fetchColumn(); };
$same = function (string $to, string $like) use ($version) { $d = open($to); $d->exec('pragma schema_version = ' . $version($like)); };
$make = function (string $name, string ...$all) use ($same) { global $argv, $file; $f = "$argv[1]/$name.db"; @unlink($f); $d = open($f); foreach ($all as $q) $d->exec($q); $d = null; $same($f, $file); return $f; };
$one = $make('one', 'create table t(b, a integer primary key, other default 9)', "insert into t(b) values('of one')");
$two = $make('two', 'create table x(y)', 'create table t(a integer primary key, b)', "insert into t(b) values('of two')", 'insert into x values(1)');
$three = $make('three', 'create table t(a integer primary key, b)', 'create table x(y)', "insert into t(b) values('of three')", 'insert into x values(3)');
$and = [...TEXTS, 'select * from x'];
between('another file by this name', function () use ($one) { global $file; rename($file, "$file.old"); copy($one, $file); }, $and);
between('one with the tables on other pages', function () use ($two) { global $file; unlink($file); rename($two, $file); }, $and);
between('those pages the other way round', function () use ($three) { global $file; unlink($file); rename($three, $file); }, $and);
copy($file, "$argv[1]/backup.db");
between('a file is changed', $sql('alter table t add column late default 3', "insert into x values('late')"), $and);
between('and restored in place', function () { global $file, $argv; file_put_contents($file, file_get_contents("$argv[1]/backup.db")); }, $and);
between('and changed as often, but otherwise', $sql('alter table t add column otherwise default 4', "insert into x values('otherwise')"), $and);
between('its text is written over', $sql('pragma writable_schema = on', "update sqlite_master set sql = 'create table x(renamed)' where name = 'x'", 'pragma writable_schema = off'), $and);

echo "== what a connection has of its own\n";
$sql('delete from t', "insert into t(b) values('one'), ('Two')")();
$q = ['select upper(b), f(b) from t', "select b from t where b like 't%'"];
request('-- a function', fn($d) => $d->sqliteCreateFunction('f', fn($x) => "first $x"), $q);
request('another by its name', fn($d) => $d->sqliteCreateFunction('f', fn($x) => "second $x"), $q);
request('one for upper()', fn($d) => $d->sqliteCreateFunction('upper', fn($x) => "mine $x"), ['select upper(b) from t']);
request('none', null, [...$q, 'select upper(b) from t']);
request('one that comes later', null, ['select upper(b) from t']);
$d = open($file); echo '  ', run($d, 'select upper(b) from t'), "\n"; $d->sqliteCreateFunction('upper', fn($x) => "late $x"); echo '  ', run($d, 'select upper(b) from t'), "\n"; $d = null;
request('and none again', null, ['select upper(b) from t']);
request('-- like', fn($d) => $d->exec('pragma case_sensitive_like = 1'), $q); request('as ever', null, $q);
$q = ['select b from t order by b collate backwards'];
request('-- a collation', fn($d) => $d->sqliteCreateCollation('backwards', fn($a, $b) => strcmp($b, $a)), $q); request('none', null, $q);
$sql('create table parent(id integer primary key)', 'create table child(p references parent(id))', 'insert into parent values(1), (2), (3)', 'insert into child values(1), (2)')();
$q = ['delete from parent where id = 1', 'insert into child values(9)', 'update child set p = 8 where p = 2'];
$on = fn($d) => $d->exec('pragma foreign_keys = on');
request('-- foreign keys', $on, $q); request('without', null, $q); request('with', $on, $q); request('off', fn($d) => $d->exec('pragma foreign_keys = off'), $q);
$q = ['select * from t', "insert into t(b) values('ro')", "select count(*) from t where b = 'ro'"];
request('-- to write', null, $q); request('to read', null, $q, [PDO::SQLITE_ATTR_OPEN_FLAGS => PDO::SQLITE_OPEN_READONLY]); request('to write', null, $q);
request('-- a temporary table of the name', function ($d) { $d->exec('create temp table t(temporary)'); $d->exec("insert into temp.t values('yes')"); }, ['select * from t']); request('none', null, ['select * from t']);
request('-- attached', fn($d) => $d->exec("attach '$argv[1]/one.db' as o"), ['select * from o.t', 'select * from t']); request('none', null, ['select * from o.t', 'select * from t']);
echo "-- an authorizer\n";
foreach ([0, 1, 0] as $denies) {
    $d = new SQLite3($file); $d->enableExceptions(true); $denies && $d->setAuthorizer(fn(int $what, ?string $table, ?string $column) => $what === SQLite3::READ && $column === 'b' ? SQLite3::DENY : SQLite3::OK);
    try { $s = $d->prepare('select b from t where a = 1'); echo '  ', json_encode($s->execute()->fetchArray(SQLITE3_NUM)), "\n"; $s->close(); } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; }
    $d->close();
}
echo "-- two at a time, and a query that outlives its connection\n";
$q = 'select a, b from t where a = 1'; $a = open($file); $b = open($file); echo '  ', run($a, $q), run($b, $q), "\n"; $a = null; $c = open($file); echo '  ', run($c, $q), run($b, $q), "\n";
$s = $c->prepare($q); $c = $b = null; $e = open($file); echo '  ', run($e, $q), "\n"; $s->execute(); echo '  ', show($s->fetchAll(PDO::FETCH_NUM)), run($e, $q), "\n"; $s = $e = null;
$e = open($file); $e->beginTransaction(); echo '  ', run($e, "update t set b = 'lost'"), "\n"; $e = null; echo '  ', run(open($file), $q), "\n";

echo "== connections at the same time\n";
$a = open($file); echo run($a, 'select max(a) from t'), "\n";
$b = open($one); foreach (TEXTS as $q) echo "  $q: ", run($b, $q), "\n"; $b = null;
echo "the one with the first file\n"; foreach (TEXTS as $q) echo "  $q: ", run($a, $q), "\n"; $a = null;
$texts = ['select 1 + 1', "select 'A' like 'a'", 'select count(*) from t'];
request('before another process writes', null, array_reverse($texts));
$writes = '$d = new PDO("sqlite:$argv[1]"); $d->exec("begin exclusive"); echo "locked\n"; fgets(STDIN);';
$p = proc_open([PHP_BINARY, '-d', 'memory_limit=1G', '-r', $writes, '--', $file], [['pipe', 'r'], ['pipe', 'w']], $pipes); echo fgets($pipes[1]);
request('while it writes', null, $texts, [PDO::ATTR_TIMEOUT => 0]); fclose($pipes[0]); proc_close($p);
request('then', null, $texts);

echo "== a setting that changes after a statement was compiled\n";
$sql('create table owner(k integer primary key)', 'create table owned(k references owner)')();
$texts = ['insert into owned values(7)', 'delete from owned'];
$d = open($file); echo run($d, $texts[0]), "\n"; $d->exec('pragma foreign_keys = on'); $d = null;
$keys = fn(PDO $d) => $d->exec('pragma foreign_keys = on');
request('with foreign keys', $keys, $texts); request('without', null, $texts);
$d = open($file); $keys($d); echo run($d, $texts[0]), "\n"; $d->exec('pragma foreign_keys = off'); $d = null;
request('without', null, $texts); request('with foreign keys', $keys, $texts);

echo "== a collation of the application\n";
$mine = fn(PDO $d) => $d->sqliteCreateCollation('mine', fn($a, $b) => strcmp($b, $a));
$texts = ['select b from t order by b', 'select b from t order by b collate mine'];
request('with it', $mine, $texts); request('without', null, $texts); request('with it', $mine, $texts);
