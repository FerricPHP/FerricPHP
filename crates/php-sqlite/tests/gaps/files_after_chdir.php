<?php // Relative names of files are those of the directory the program has gone to.
require __DIR__ . '/ask.php';
foreach (['one', 'two'] as $dir) {
    mkdir("$argv[1]/$dir"); chdir("$argv[1]/$dir");
    foreach ([new PDO('sqlite:a.db'), new PDO('sqlite:file:b.db?mode=rwc')] as $i => $d) {
        ask($d, 'create table t(a)', "insert into t values('$dir $i')", "attach 'c$i.db' as c", "attach 'file:d$i.db?mode=rwc' as d", 'create table c.u(a)', 'create table d.v(a)', "vacuum into 'e$i.db'", "attach 'missing/x.db' as x");
        $d = null;
    }
    $s = new SQLite3('f.db');
    var_dump($s->exec("create table t(a); attach 'g.db' as g; create table g.u(a)"));
    $s->close();
}
chdir('../one');
$d = new PDO('sqlite::memory:');
ask($d, "attach 'a.db' as a", 'select * from a.t', "attach '../two/b.db' as b", 'select * from b.t');
$d = $s = null;
foreach (['one', 'two'] as $dir) echo $dir, ': ', implode(' ', array_diff(scandir("$argv[1]/$dir"), ['.', '..'])), "\n";
