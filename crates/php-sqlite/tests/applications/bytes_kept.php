<?php // Strings that aren't UTF-8 keep their bytes: bound, in the SQL, through functions, and compared.
$b = "\x00\xff\x80\xfe\x61"; $z = md5('x', true);
$p = PDO::connect('sqlite::memory:');
$p->exec('create table t(id integer primary key, v, w text)');
$p->prepare('insert into t(v, w) values(?, ?)')->execute([$b, $z]);
$p->prepare('insert into t(v, w) values(?, ?)')->execute(["caf\xe9", "\x80\x81"]);
foreach ($p->query('select v, w from t order by id') as $r) echo bin2hex($r['v']), ' ', bin2hex($r['w']), "\n";
$s = $p->prepare('select ?'); $s->execute(["\xff"]); echo bin2hex($s->fetchColumn()), "\n";
$s = $p->prepare('select count(*) from t where v = ?'); $s->execute([$b]); echo $s->fetchColumn(), "\n";
$s = $p->prepare('update t set w = ? where w = ?'); $s->execute(["\xfe", $z]); echo $s->rowCount(), "\n";
$p->exec("insert into t(v, w) values('it''s caf\xe9', 'plain'); insert into t(v) values('next')");
echo bin2hex($p->query('select v from t where id = 3')->fetchColumn()), ' ', $p->query('select v from t where id = 4')->fetchColumn(), "\n";
echo $p->query("select count(*) from t /* \xe9 */ where v = 'it''s caf\xe9' -- \xe9")->fetchColumn(), "\n";
echo $p->query("select 1 as 'n' where 'a' = 'a'")->fetchColumn(), "\n";
$p->createFunction('bin', fn() => "\xff\xfe", 0); echo bin2hex($p->query('select bin()')->fetchColumn()), "\n";
$p->createFunction('hx', fn($x) => bin2hex($x), 1); $s = $p->prepare('select hx(?)'); $s->execute(["\xff\xfe"]); echo $s->fetchColumn(), "\n";
$q = new SQLite3(':memory:'); $q->exec('create table t(v)');
$s = $q->prepare('insert into t values(?)'); $s->bindValue(1, "\xff\x80a", SQLITE3_TEXT); $s->execute(); echo bin2hex($q->querySingle('select v from t')), "\n";
$q->exec("insert into t values('\xe9'); insert into t values('after')"); echo bin2hex($q->querySingle('select v from t where rowid = 2')), ' ', $q->querySingle('select v from t where rowid = 3'), "\n";
