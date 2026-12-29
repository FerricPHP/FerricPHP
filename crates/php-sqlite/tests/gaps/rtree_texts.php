<?php // What is in sqlite_schema after each statement that can write it, beside triggers that write to R*Tree tables. SQLite itself reads each file at the end, if it is installed.
require __DIR__ . '/ask.php';
$n = 0;
$texts = "select name, tbl_name, sql from %s where type in ('trigger', 'view')";
// (VACUUM writes the texts in words of ours, with any table.)
$copied = "select name, tbl_name, instr(sql, '__ferric') + instr(sql, '_rowid') from %s where type in ('trigger', 'view')";
$make = ['create table t(a, b)', 'create table u(a, b)', 'create table log(n)', 'create virtual table w using rtree(id, x0, x1, +c)',
    "create trigger t1 after insert on t begin insert into log values('t1'); insert into w values(new.a, 1, 2, 'c'); delete from w where id = new.a - 1; update w set x1 = 9, c = c || rowid where id = new.a; end",
    "create trigger t2 after insert on t begin insert into log values('t2 ' || new.a); end",
    "create trigger t3 before insert on t when new.a > 0 begin insert or replace into w(id, x0, x1) select new.a + 100, count(*), 50 from t; insert into log select 't3 ' || count(*) from w; end",
    'create trigger u1 after update of a on u begin update or ignore w set (x0, x1) = (select min(a), max(a) from t) where id = new.a; end',
    'create view v as select w.id, x0 from w join t on t.a = w.id'];
function sqlite_says(string $file): void
{
    $php = '/usr/bin/php8.5';
    if (!is_executable($php)) return;
    $code = <<<'C'
        $d = new PDO("sqlite:$argv[1]"); $said = [];
        $all = fn($q) => $d->query($q)->fetchAll(PDO::FETCH_COLUMN);
        foreach ($all("select type || ' ' || name from sqlite_schema where instr(sql, '__ferric') or instr(sql, char(1)) or typeof(sql) <> 'text' and sql is not null") as $o) $said[] = "$o has a text that isn't the user's";
        foreach ($all('pragma integrity_check') as $s) $said[] = $s;
        foreach ($all("select rtreecheck(name) from sqlite_schema where sql like 'create virtual table%rtree%'") as $s) $said[] = $s;
        try { $d->exec('begin');
        foreach ($all("select distinct tbl_name from sqlite_schema where type = 'trigger'") as $t) $d->exec("insert into \"$t\" default values; update \"$t\" set rowid = rowid; delete from \"$t\"");
        foreach ($all("select name from sqlite_schema where type = 'view'") as $v) $all("select * from \"$v\"");
        $d->exec('rollback'); } catch (Exception $e) { $said[] = $e->getMessage(); }
        echo implode("\n", array_diff($said, ['ok']));
        C;
    $said = shell_exec(implode(' ', array_map('escapeshellarg', [$php, '-d', 'memory_limit=1G', '-r', $code, $file])) . ' 2>&1');
    if ($said && !str_contains($said, 'could not find driver')) echo "SQLite says: $said\n";
}
function way(string $title, array $statements, string $in = 'main', bool $sqlite = false): void
{
    global $argv, $copied, $make, $n, $texts;
    echo "\n-- $title\n";
    $file = $argv[1] . '/w' . ++$n . '.db';
    if ($sqlite && is_executable('/usr/bin/php8.5')) {
        $code = '$d = new PDO("sqlite:$argv[1]"); foreach (array_slice($argv, 2) as $s) $d->exec($s);';
        shell_exec(implode(' ', array_map('escapeshellarg', ['/usr/bin/php8.5', '-d', 'memory_limit=1G', '-r', $code, $file, ...$make])) . ' 2>&1');
    }
    $has = is_file($file) && filesize($file) > 0;
    $d = new PDO("sqlite:$file");
    if (!$has) foreach ($make as $s) $d->exec($s);
    if ($in !== 'main') {
        $d = new PDO('sqlite::memory:');
        $d->exec("attach '$file' as $in");
    }
    foreach ($statements as $s) ask($d, $s);
    ask($d, sprintf(in_array('vacuum', $statements) ? $copied : $texts, "$in.sqlite_schema"), "select id, x0, x1, c from $in.sqlite_schema, w where name = 'w' or name = 'w2'", "select n from $in.log order by rowid", "select * from $in.v");
    $d = null;
    sqlite_says($file);
    // Read again, and by another connection than that which made it.
    $d = new PDO("sqlite:$file");
    foreach ($d->query("select distinct tbl_name from sqlite_schema where type = 'trigger' order by 1")->fetchAll(PDO::FETCH_COLUMN) as $t) ask($d, "insert into \"$t\" values(" . implode(', ', array_fill(0, count($d->query("pragma table_info(\"$t\")")->fetchAll()), '60')) . ')');
    ask($d, 'select n from log order by rowid', 'select count(*) from v');
    $d = null;
    sqlite_says($file);
}
$write = fn(string $t) => ["insert into $t(a, b) values(5, 5)", "insert into $t(a, b) values(6, 6)", 'insert into u values(6, 6)', 'update u set a = a'];

way('a table is renamed', ['alter table t rename to tt', ...$write('tt')]);
way('then its column, in the same connection', ['alter table t rename to "t t"', 'alter table "t t" rename column a to "a a"', 'insert into "t t" values(5, 5)', 'insert into "t t" values(6, 6)', 'alter table "t t" rename column "a a" to a', 'insert into "t t" values(7, 7)']);
way('a column', ['alter table t rename column a to aa', 'insert into t values(5, 5)', 'alter table u rename column a to aa', 'insert into u values(5, 5)', 'update u set aa = 5']);
way('a table that no trigger is on', ['alter table log rename to logs', 'alter table logs rename to log', 'alter table log rename column n to m', 'alter table log rename column m to n', ...$write('t')]);
way('columns are added and dropped', ['alter table t add column c', 'alter table u add column c default 5', 'alter table t drop column c', 'alter table t drop column b', 'alter table log add column z', 'alter table log drop column z', 'alter table t add column b', ...$write('t')]);
way('all in one transaction', ['begin', 'alter table t rename to tt', 'alter table tt rename column a to aa', 'insert into tt values(5, 5)', 'alter table tt rename to t', 'alter table t rename column aa to a', 'alter table t drop column b', 'alter table t add column b', ...$write('t'), 'commit']);
way('and undone', ['begin', 'alter table t rename to tt', 'insert into tt values(1, 1)', 'savepoint s', 'alter table tt rename column a to aa', 'rollback to s', 'insert into tt values(2, 2)', 'rollback', 'alter table t rename column a to aa', 'alter table t rename column aa to a', ...$write('t')]);
way('an ALTER TABLE that is refused', ['alter table t rename to u', 'alter table t rename column a to b', 'alter table t rename column z to y', 'alter table u drop column a', ...$write('t')]);
way('the R*Tree table is renamed', [...$write('t'), 'alter table w rename to w2', 'insert into t values(7, 7)', 'update u set a = 7', 'begin', 'alter table w2 rename to w3', 'insert into t values(8, 8)', 'rollback', 'alter table w2 rename to w', 'insert into t values(9, 9)', 'alter table t rename to tt', 'insert into tt values(10, 10)']);
way('the triggers are made anew', ['drop trigger t1', 'create trigger t1 after insert on t begin insert into w(id) values(-new.a); end', 'create trigger if not exists t2 after insert on t begin insert into w(id) values(0); end', ...$write('t'), 'alter table t rename to tt', 'alter table tt rename to t']);
way('the R*Tree table is made anew', ['drop table w', 'insert into t values(1, 1)', 'create virtual table w using rtree_i32(id, x0, x1, +c)', ...$write('t'), 'alter table t rename to tt', 'alter table tt rename column a to aa', 'alter table tt rename column aa to a', 'alter table tt rename to t']);
way('VACUUM', ['vacuum', ...$write('t'), 'alter table t rename to tt', 'vacuum', 'alter table tt rename column a to aa', 'vacuum', 'alter table tt rename column aa to a', 'alter table tt rename to t']);
way('a file SQLite made', ['alter table t rename column a to aa', 'alter table t rename to tt', 'insert into tt values(5, 5)', 'alter table w rename to w2', 'insert into tt values(6, 6)', 'alter table tt drop column b', 'alter table w2 rename to w', 'insert into tt values(7)', 'update u set a = 8', 'vacuum', 'alter table tt rename column aa to a', 'alter table tt rename to t', 'insert into t values(8)'], sqlite: true);
way('columns with the names of those of the R*Tree table', ['create table s(id, x0)', 'create trigger s1 after insert on s begin update w set X0 = x0 + new.x0, c = "x0" where rowid = new.id and "x1" > 1; delete from w where Id = new.id - 1 and x0 > new.x0 - 100; insert into log select id from w where x0 > new.x0; end', 'insert into t values(5, 5)', 'insert into s values(5, 1)', 'alter table s rename column x0 to x1', 'insert into s values(6, 1)', 'alter table s rename column id to rowid', 'insert into s values(5, 1)', 'alter table s rename to w3', 'insert into w3 values(6, 1)', "select sql from sqlite_schema where name = 's1'"]);
way('an attached file', ['alter table other.t rename to tt', 'insert into tt values(5, 5)', 'alter table other.tt rename column a to aa', 'insert into tt values(6, 6)', 'alter table other.w rename to w2', 'insert into tt values(7, 7)', 'alter table other.w2 rename to w', 'alter table other.tt drop column b', 'insert into tt values(8)', 'create trigger other.t4 after insert on tt begin delete from w where id = new.aa + 100; end', 'insert into tt values(9)'], 'other');

echo "\n-- TEMP triggers\n";
$d = new PDO("sqlite:$argv[1]/temp.db");
foreach (['create table t(a, b)', 'create table u(a)', 'create virtual table w using rtree(id, x0, x1)', 'create temp trigger p1 after insert on t begin insert into w values(new.a, 1, 2); end', 'create temp trigger p2 after insert on main.t begin update w set x1 = x1 + 1 where id = new.a; delete from w where id = new.a - 1; end'] as $s) $d->exec($s);
// (Their texts aren't quite SQLite's, with any table.)
$temp = "select name, tbl_name, sql like '%w2%', sql like '%new.aa%', instr(sql, '__ferric') from sqlite_temp_schema where type = 'trigger'";
ask($d, 'insert into t values(1, 1)', 'alter table t rename to tt', $temp, 'insert into tt values(2, 2)', 'alter table tt rename column a to aa', $temp, 'insert into tt values(3, 3)', 'alter table u rename to u2', 'alter table u2 rename column a to b', 'alter table u2 add column c', 'alter table tt drop column b', 'insert into tt values(4)', 'alter table w rename to w2', $temp, 'insert into tt values(5)', 'select * from w2',
    'create virtual table temp.w2 using rtree(id, x0, x1)', 'insert into tt values(6)', 'select * from temp.w2', 'select id from main.w2', 'alter table main.w2 rename to w', $temp, 'insert into tt values(7)', 'select * from temp.w2', 'drop table temp.w2', "select name from sqlite_schema where instr(sql, '__ferric')");
$d = null;
sqlite_says("$argv[1]/temp.db");

echo "\n-- copies, and several connections\n";
$one = new PDO("sqlite:$argv[1]/one.db");
$two = new PDO("sqlite:$argv[1]/one.db");
ask($two, 'select * from sqlite_schema');
foreach ($make as $s) $one->exec($s);
ask($two, 'insert into t values(5, 5)', 'alter table t rename to tt');
ask($one, 'insert into tt values(6, 6)', 'alter table tt rename column a to aa');
ask($two, 'insert into tt values(7, 7)', 'alter table tt rename column aa to a');
$two->exec("vacuum into '$argv[1]/into.db'");
$from = new SQLite3("$argv[1]/one.db");
$to = new SQLite3("$argv[1]/copy.db");
var_dump($from->backup($to), $from->backup($to), $to->exec('insert into tt values(8, 8)'), $to->exec('alter table tt rename to t'), $to->exec('alter table t rename column a to aa'), $to->exec('insert into t values(9, 9)'), $from->exec('insert into tt values(8, 8)'));
$from->close();
$to->close();
foreach (['one', 'into', 'copy'] as $name) {
    $d = new PDO("sqlite:$argv[1]/$name.db");
    $t = $name === 'copy' ? 't' : 'tt';
    ask($d, sprintf($name === 'into' ? $copied : $texts, 'sqlite_schema'), "insert into $t values(20, 20)", 'select id from w', 'select n from log order by rowid', "alter table $t rename to t9", 'insert into t9 values(21, 21)', "select rtreecheck('w')");
    $d = null;
    sqlite_says("$argv[1]/$name.db");
}
