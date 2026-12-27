<?php // What is committed is in the database file: a copy of it, made while it is open, has every row.
$f = $argv[1] . '/o.db'; $n = 0;
function copied($f, $sql = 'select count(*) from t') { global $n; $c = $f . '.copy' . ++$n; copy($f, $c); return (new PDO("sqlite:$c"))->query($sql)->fetchColumn(); }
$d = new PDO("sqlite:$f"); $d->exec('create table t(a)'); echo copied($f), "\n";
for ($i = 0; $i < 20; $i++) { $d->exec("insert into t values($i)"); if (copied($f) != $i + 1) echo "row $i missing\n"; }
$d->beginTransaction(); $s = $d->prepare('insert into t values(?)'); for ($i = 0; $i < 500; $i++) $s->execute([str_repeat('x', $i)]);
$d->commit(); echo copied($f), "\n";
$s->execute(['one more']); echo copied($f), "\n";
echo $d->query("insert into t values('r') returning a")->fetchColumn(), ' ', copied($f), "\n";
$d->exec('update t set a = 1; delete from t where rowid > 100'); echo copied($f, 'select sum(a) from t'), "\n";
$d->exec('pragma user_version = 7'); echo copied($f, 'pragma user_version'), "\n";
$q = new SQLite3($f); $q->exec("insert into t values('s')"); echo copied($f), "\n";
$s = $q->prepare('insert into t values(:a)'); $s->bindValue(':a', 'p'); $s->execute(); echo copied($f), "\n";
echo $d->query('pragma journal_mode')->fetchColumn(), "\n";
