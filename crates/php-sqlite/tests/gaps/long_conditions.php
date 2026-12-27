<?php // Conditions and sums of up to 1,000 terms, as query builders write them.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a); insert into t values(5)');
$n = fn($word, $count) => $d->query('select count(*) from t where ' . implode(" $word ", array_map(fn($i) => 'a ' . ($word === 'or' ? '=' : '<>') . " $i", range($word === 'or' ? 1 : 10, $count))))->fetchColumn();
foreach ([['or', 90], ['or', 150], ['and', 900]] as [$word, $count]) try { $r = $n($word, $count); echo "$word $count: $r\n"; } catch (PDOException $e) { echo "$word $count: ", $e->getMessage(), "\n"; }
try { echo strlen($d->query('select ' . implode(' || ', array_fill(0, 300, "'x'")))->fetchColumn()), "\n"; } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
try { $n('and', 1200); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
