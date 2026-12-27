<?php // String literals as the names of columns in table constraints, as CakePHP's tests write them.
$d = new PDO('sqlite::memory:');
$d->exec("create table t('single_''quotes' integer, \"double_\"\"quotes\" integer, 'plain' integer, unique('single_''quotes', 'plain'), unique (\"double_\"\"quotes\"))");
$d->exec("create table u('it''s' integer, b, primary key('it''s', b))");
foreach (['t', 'u'] as $t) echo json_encode($d->query("select name, pk from pragma_table_info('$t')")->fetchAll(PDO::FETCH_NUM)), "\n";
$d->exec('insert into t values(1, 2, 3)');
try { $d->exec('insert into t values(1, 3, 3)'); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
