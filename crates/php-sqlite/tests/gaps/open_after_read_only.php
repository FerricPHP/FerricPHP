<?php // A connection that only reads doesn't keep others from writing, sees what they commit, and leaves the file alone.
require __DIR__ . '/ask.php';
$n = 0;
$open = fn(string $f, string $mode = 'rwc') => new PDO("sqlite:file:$f?mode=$mode", null, null, [PDO::ATTR_TIMEOUT => 0]);
foreach (['delete', 'wal'] as $mode) foreach (['it has read', 'it has not'] as $how) {
    echo "== $mode, $how\n";
    $f = "$argv[1]/" . $n++ . '.db';
    $d = $open($f);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table t(a unique); insert into t values(1)');
    $d = null;
    $before = md5_file($f);
    $reads = $open($f, 'ro');
    if ($how === 'it has read') ask($reads, 'select a from t');
    ask($reads, 'insert into t values(0)', 'pragma journal_mode');
    if ($mode === 'delete') ask($reads, 'pragma journal_mode = wal');
    $reads = null;
    echo '  the file is ', md5_file($f) === $before ? 'as it was' : 'another', "\n";

    $reads = $open($f, 'ro');
    if ($how === 'it has read') ask($reads, 'select a from t');
    $writes = $open($f);
    ask($writes, 'insert into t values(2)', 'create table u(b)');
    ask($reads, 'select a from t', 'select count(*) from u', 'insert into t values(0)', 'create table v(a)');
    $writes->exec('begin; insert into t values(3)');
    ask($reads, 'select a from t');
    $writes->exec('commit');
    ask($reads, 'select a from t');
    process($f, 'insert into t values(4)');
    ask($reads, 'select a from t');
    $writes = null;
    ask($reads, 'select count(*) from t', 'insert into t values(0)');
    $writes = $open($f);
    $reads = null;
    ask($writes, 'insert into t values(5)', 'select a from t', 'pragma journal_mode', 'pragma integrity_check');
    $writes = null;
}
echo "== alone, while another process writes\n";
$reads = $open("$argv[1]/0.db", 'ro');
ask($reads, 'select count(*) from t');
process("$argv[1]/0.db", 'insert into t values(6)');
ask($reads, 'select count(*) from t');
echo "== what it leaves\n";
ask($reads, 'begin immediate', 'select count(*) from t', 'commit');
$other = "$argv[1]/other.db"; // As another version of the library left it.
$bytes = substr_replace(file_get_contents("$argv[1]/0.db"), pack('N', 3000000), 96, 4);
file_put_contents($other, $bytes);
$db = $open($other, 'ro');
ask($db, 'begin immediate', 'commit');
$db = null;
echo '  ', file_get_contents($other) === $bytes ? 'as it was' : 'another file', ', ', count(glob("$other*")), " file\n";
$flag = new PDO("sqlite:$argv[1]/0.db", null, null, [Pdo\Sqlite::ATTR_OPEN_FLAGS => Pdo\Sqlite::OPEN_READONLY]);
foreach (['a name with mode=ro' => $reads, 'the flag' => $flag] as $by => $db) {
    try {
        $db->exec("attach '$argv[1]/new.db' as n");
        echo "  opened by $by: attached\n";
    } catch (PDOException $e) {
        echo "  opened by $by: ", str_replace($argv[1], 'DIR', $e->getMessage()), "\n";
    }
    $db = null;
    array_map('unlink', glob("$argv[1]/new*"));
}
$flag = null;
$reads = null;
echo '  ', json_encode(array_map('basename', array_merge(glob("$argv[1]/0.db*"), glob("$argv[1]/new*")))), "\n";
