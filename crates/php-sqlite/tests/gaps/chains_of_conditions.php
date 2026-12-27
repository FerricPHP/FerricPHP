<?php
// Long chains of AND, OR and || mean the same as short ones.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec("create table t(a, b, c); insert into t values(1, 2, null), (3, 4, 'x'), (null, null, 'y'), (250, 1, 'z')");
$one = function (string $name, string $sql) use ($d) {
    try {
        $rows = $d->query($sql)->fetchAll(PDO::FETCH_NUM);
        echo $name, ' ', strlen($r = json_encode($rows)) > 200 ? md5($r) : $r, "\n";
    } catch (PDOException $e) {
        echo $name, ' ', $e->getMessage(), "\n";
    }
};
$n = range(1, 300);
$one('or', 'select a from t where ' . implode(' or ', array_map(fn($i) => "a = $i", $n)));
$one('or and', 'select a from t where ' . implode(' or ', array_map(fn($i) => "a = $i and b = 1", $n)));
$one('and', 'select a from t where ' . implode(' and ', array_map(fn($i) => "a <> $i + 3", $n)));
$one('null', 'select ' . implode(' and ', array_fill(0, 200, 'null')) . ', ' . implode(' or ', array_fill(0, 200, 'null')));
$one('null and 0', 'select ' . implode(' and ', array_fill(0, 200, 'null')) . ' and 0');
$one('between', 'select a from t where ' . implode(' and ', array_map(fn($i) => "a not between $i + 3 and $i + 4", $n)));
$one('case', 'select case when ' . implode(' or ', array_map(fn($i) => "a = $i", $n)) . " then 'in' else 'out' end from t");
$one('not', 'select a from t where ' . implode(' and ', array_map(fn($i) => "not a = $i + 1", $n)));
$one('concat', "select " . implode(' || ', array_map(fn($i) => "'$i'", $n)) . ' as x');
$one('concat null', 'select ' . implode(' || ', array_fill(0, 200, "'a'")) . ' || c from t where c is null');
$one('like', 'select c from t where ' . implode(" or ", array_map(fn($i) => "c like 'x$i' escape '!' or c is not distinct from 'y'", $n)));
$one('mixed', 'select a from t where (' . implode(' or ', array_map(fn($i) => "(a = $i and (b = 1 or b = 2))", $n)) . ') and a in (1, 250)');
$s = $d->prepare('select a from t where ' . implode(' or ', array_fill(0, 300, 'a = ?')));
$s->execute($n);
echo json_encode($s->fetchAll(PDO::FETCH_NUM)), "\n";
$one('too long', 'select 1 where ' . implode(' or ', array_fill(0, 1001, '1 = 2')));
