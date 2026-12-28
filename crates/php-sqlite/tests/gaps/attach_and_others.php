<?php // A file that is attached stays open to everybody else, and keeps its journal mode.
require __DIR__ . '/ask.php';
$file = function (string $name) use ($argv): string {
    $d = new PDO("sqlite:$argv[1]/$name.db");
    $d->exec('create table t(a unique); insert into t values(1)');
    return "$argv[1]/$name.db";
};
foreach (['memory' => ':memory:', 'private' => '', 'file' => "$argv[1]/main.db"] as $name => $main) {
    echo "== attached to: $name\n";
    $f = $file("to-$name");
    $d = new PDO("sqlite:$main");
    $d->exec("attach '$f' as f");
    ask($d, 'select a from f.t');
    $other = new PDO("sqlite:$f");
    ask($other, 'insert into t values(2)', 'pragma journal_mode');
    ask($d, 'select a from f.t', 'insert into f.t values(3)', 'create table f.u(b)');
    ask($other, 'select a from t', 'insert into u values(4)');
    copy($f, "$f-copy");
    ask(new PDO("sqlite:$f-copy"), 'select a from t', 'select b from u');
    $d->exec('detach f');
    ask($other, 'insert into t values(5)');
    $other = null;
    echo '  files ', count(glob("$f*")) - 1, "\n";
    $d->exec("attach '$f' as f");
    ask($d, 'select count(*) from f.t');
    $d = null;
    ask(new PDO("sqlite:$f"), 'select count(*) from t', 'pragma journal_mode', 'pragma integrity_check');
}
echo "== a file that is made\n";
$d = new PDO('sqlite::memory:');
$new = "$argv[1]/new.db";
$d->exec("attach '$new' as f");
ask($d, 'create table f.t(a)');
$other = new PDO("sqlite:$new");
ask($other, 'insert into t values(1)');
ask($d, 'select a from f.t');
echo "== none is made\n";
foreach (["'file:$argv[1]/rw.db?mode=rw' as g", "'$argv[1]/used.db' as f", "'$argv[1]/main2.db' as main"] as $attach) {
    try {
        $d->exec("attach $attach");
        echo "  attached\n";
    } catch (PDOException $e) {
        echo '  ', str_replace($argv[1], 'DIR', $e->getMessage()), "\n";
    }
}
echo '  ', json_encode(array_map(basename(...), array_merge(...array_map(fn($n) => glob("$argv[1]/$n.db*"), ['rw', 'used', 'main2'])))), "\n";
echo "== inside a transaction\n";
$d->beginTransaction();
$d->exec('insert into f.t values(2)');
ask($other, 'select a from t');
$d->commit();
ask($other, 'select a from t', 'insert into t values(3)');
echo "== another process\n";
process($new, 'insert into t values(4)', 'select a from t');
ask($d, 'select a from f.t');
