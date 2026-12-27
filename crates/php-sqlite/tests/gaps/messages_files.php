<?php // Error messages and codes for files that can't be used.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db";
$d = new PDO("sqlite:$f");
$d->exec('create table t(a)');
$d->exec('with recursive c(n) as (select 1 union all select n + 1 from c where n < 500) insert into t select zeroblob(100) from c');
$d = null;
file_put_contents("$argv[1]/cut.db", substr(file_get_contents($f), 0, 20000));
ask(new PDO("sqlite:$argv[1]/cut.db"), 'select count(*) from t');
file_put_contents("$argv[1]/bad.db", substr_replace(file_get_contents($f), str_repeat("\xff", 4096), 8192, 4096));
try { var_dump((new PDO("sqlite:$argv[1]/bad.db"))->query('pragma quick_check')->fetchColumn() === 'ok'); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
try { (new PDO("sqlite:$f"))->exec("attach '$argv[1]/missing/b.db' as b"); } catch (PDOException $e) { echo str_replace($argv[1], 'DIR', $e->getMessage()), "\n"; }
