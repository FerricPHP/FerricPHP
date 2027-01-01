<?php // Statements that differ only in their values: what one leaves behind isn't seen in the next one
[, $dir] = $argv;
function rows($r): string {
    if (!is_object($r)) return var_export($r, true);
    $all = [];
    while ($row = $r->fetchArray(SQLITE3_NUM)) $all[] = implode('/', array_map(fn($v) => var_export($v, true), $row));
    return implode(' ', $all);
}
$d = new SQLite3("$dir/a.db");
$d->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, b INT, c); CREATE INDEX i ON t(a); CREATE TABLE p(x INT, y); CREATE INDEX pi ON p(y) WHERE x = 1");
for ($i = 1; $i <= 30; $i++) $d->exec("INSERT INTO t VALUES($i, 'text $i', " . ($i % 7) . ", '" . ($i % 3) . "')");
echo rows($d->query('SELECT count(*), sum(b), group_concat(typeof(c)) FROM t')), "\n";
foreach ([1, 2, 3, '4', "'5'", '6.0', "'x'", 'NULL', '-1', '- 2', 99999999999999999999, 9223372036854775807, '0x1f', "x'31'", "'it''s'", '1+1', '?', '(3)', '7 -- c', "7\n", '8;', "'9' ; "] as $v) {
    echo "$v: ", @rows($d->querySingle("SELECT a FROM t WHERE id=$v")), ' | ', rows(@$d->query("SELECT id,a FROM t WHERE c=$v OR b=$v AND id<5")), ' | ', rows(@$d->query("SELECT id, b=$v, $v FROM t WHERE b IN ($v,3) AND id>=$v LIMIT 2")), ' ', $d->lastErrorMsg(), "\n";
}
foreach ([1, 2, 3] as $v) {
    $s = $d->prepare("SELECT a, 1 FROM t WHERE id=$v");
    $r = $s->execute();
    echo $s->paramCount(), ' ', var_export(@$s->bindValue(1, 7), true), ' ', @$s->getSQL(), ' ', @$s->getSQL(true), ' ', rows($r), ' ';
    $s->reset(); $s->clear();
    echo rows($s->execute()), ' ', $r->columnName(0), $r->columnName(1), "\n";
}
echo rows($d->querySingle("SELECT a, b=2 FROM t WHERE id=4", true)), "\n";
foreach ([1, 2, 1, 2, 3] as $v) {
    $d->exec("INSERT INTO p(x, y) VALUES($v, $v), (1, " . (9 - $v) . ")");
    echo rows($d->query("SELECT x, y FROM p WHERE x=$v")), ' | ', rows($d->query("SELECT x, y FROM p WHERE x=$v AND y>0")), "\n";
}
foreach ([1, 2, 3, 4, 5] as $v) {
    echo var_export(@$d->exec("INSERT INTO t(id, a) VALUES($v, 'again')"), true), ' ', $d->lastErrorCode(), ' ', $d->lastErrorMsg(), ' ';
    echo var_export($d->exec("UPDATE t SET a='new $v', b=$v WHERE id=$v"), true), ' ', $d->changes(), ' ', $d->querySingle("SELECT a || b FROM t WHERE id=$v"), ' ';
    echo var_export($d->exec("DELETE FROM t WHERE id=" . ($v + 20)), true), ' ', $d->changes(), ' ', $d->lastInsertRowID(), "\n";
}
// The schema changes in between.
foreach ([1, 2, 3, 4] as $v) {
    if ($v == 3) $d->exec('ALTER TABLE t ADD COLUMN z DEFAULT 5');
    echo rows($d->query("SELECT * FROM t WHERE id=$v")), "\n";
    if ($v == 3) $d->createFunction('upper', fn($x) => "mine $x");
    echo $d->querySingle("SELECT upper(a) FROM t WHERE id=$v"), "\n";
}
// Another connection has it after this one, and a changed file is seen.
foreach ([5, 6, 7, 8] as $v) {
    $e = new SQLite3("$dir/a.db");
    if ($v == 7) $d->exec('DROP INDEX i; ALTER TABLE t RENAME COLUMN a TO aa; ALTER TABLE t ADD COLUMN a DEFAULT 1');
    echo $e->querySingle("SELECT a FROM t WHERE id=$v"), ' ', $e->querySingle("SELECT a FROM t WHERE id=" . ($v + 1)), "\n";
    $e->close();
}
// Results that are open at once.
$a = $d->query('SELECT id FROM t WHERE id<4'); $b = $d->query('SELECT id FROM t WHERE id<3'); $c = $d->query('SELECT id FROM t WHERE id<2');
echo $a->fetchArray()[0], $b->fetchArray()[0], $c->fetchArray()[0], $a->fetchArray()[0], $b->fetchArray()[0], var_export($c->fetchArray(), true), $a->fetchArray()[0], "\n";
$d->setAuthorizer(fn($action, ...$of) => $action == SQLite3::READ && $of[1] == 'b' ? SQLite3::IGNORE : SQLite3::OK);
foreach ([1, 2, 3] as $v) echo rows($d->query("SELECT b, id FROM t WHERE id=$v")), "\n";
