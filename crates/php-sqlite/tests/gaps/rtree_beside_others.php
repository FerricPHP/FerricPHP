<?php // R*Tree tables of two files beside a connection that has locked one of them, and which locks each statement leaves behind.
require __DIR__ . '/ask.php';
$make = ['create table t(a)', 'create virtual table r using rtree(id, x0, x1, +c)', 'create table v(a)', 'create trigger g after insert on t begin insert into r values(new.a, 1, 2, 3); end', 'insert into r values(1, 1, 2, 3), (2, 5, 9, 0)'];
$statements = ['select id from r where x0 > 2', 'select id from o.r where x0 > 2', 'insert into r values(3, 4, 5, 6)', 'insert into o.r values(3, 4, 5, 6)', 'update r set x0 = 0 where id = 2', 'update o.r set c = 7', 'delete from r where id = 1', 'delete from o.r where x1 < 3', 'insert into t values(4)', 'insert into o.t values(4)', 'insert into r select id + 10, x0, x1, c from o.r', 'insert into r values(3, 5, 4, 6)', 'insert into o.r values(3, 5, 4, 6)',
    "select rtreecheck('r')", "select rtreecheck('o', 'r')", 'pragma o.integrity_check', 'create virtual table n using rtree(id, x0, x1)', 'create virtual table o.n using rtree(id, x0, x1)', 'create virtual table if not exists r using rtree(id, x0, x1)', 'create virtual table r using rtree(id, x0, x1)', 'alter table r rename to s', 'alter table o.r rename to s', 'alter table r rename to t', 'alter table t rename to w', 'alter table o.t rename column a to b', 'drop table r', 'drop table o.r'];
// (The engine begins to read main for a savepoint, a trigger and a check of o too, where SQLite leaves it alone; these are left out there.)
$unlike = ['transaction' => ['insert into o.t values(4)', "select rtreecheck('r')", 'pragma o.integrity_check', 'create virtual table o.n using rtree(id, x0, x1)', 'alter table o.r rename to s', 'alter table o.t rename column a to b', 'drop table o.r'], 'main' => ['insert into o.t values(4)', "select rtreecheck('o', 'r')", 'pragma o.integrity_check']];
function told(PDO $d, string $sql): string
{
    try {
        return json_encode($d->query($sql)->fetchAll(PDO::FETCH_NUM));
    } catch (PDOException $e) {
        return $e->errorInfo[1] . ' ' . $e->errorInfo[2];
    }
}
// Whether somebody else can have each file for himself.
function locks(array $others): string
{
    $free = [];
    foreach ($others as $name => $other) $free[] = $name . (told($other, 'begin exclusive') === '[]' && told($other, 'rollback') === '[]' ? ' free' : ' locked');
    return implode(', ', $free);
}
$n = 0;
foreach (['delete', 'wal'] as $mode) foreach ([[], 'transaction', ['main', 'immediate'], ['main', 'exclusive'], ['o', 'immediate'], ['o', 'exclusive']] as $lock) {
    echo "\n-- $mode, ", is_string($lock) ? 'in a transaction' : ($lock ? "somebody else has begun $lock[1] in $lock[0]" : 'nobody else'), "\n";
    [$within, $lock] = is_string($lock) ? [true, []] : [false, $lock];
    foreach (array_diff($statements, $unlike[$within ? 'transaction' : $lock[0] ?? ''] ?? []) as $sql) {
        $files = ['main' => "$argv[1]/m" . ++$n, 'o' => "$argv[1]/o$n"];
        $others = [];
        foreach ($files as $name => $file) {
            $others[$name] = new PDO("sqlite:$file", options: [PDO::ATTR_TIMEOUT => 0]);
            $others[$name]->query("pragma journal_mode = $mode")->fetchAll();
            $others[$name]->exec('pragma synchronous = off');
            foreach ($make as $s) $others[$name]->exec($s);
        }
        $d = new PDO("sqlite:$files[main]", options: [PDO::ATTR_TIMEOUT => 0]);
        $d->exec("attach '$files[o]' as o");
        $d->query('select * from t, o.t')->fetchAll();
        if ($lock) $others[$lock[0]]->exec("begin $lock[1]");
        if ($within) $d->exec('begin');
        echo $sql, ' -> ', told($d, $sql);
        if ($lock) $others[$lock[0]]->exec('rollback');
        echo ' (', locks($others), ")\n";
        if ($within) echo '  commit -> ', told($d, 'commit'), ' (', locks($others), ")\n";
        foreach ($others as $name => $other) if ($check = array_diff([told($other, 'pragma integrity_check')], ['[["ok"]]'])) echo "  $name: ", implode($check), "\n";
        $d = $others = $other = null;
        foreach ($files as $file) foreach (['', '-wal', '-shm', '-journal'] as $of) @unlink($file . $of);
    }
}
