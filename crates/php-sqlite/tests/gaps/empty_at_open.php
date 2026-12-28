<?php
// A database file that is empty or not there yet when it is opened, and gets
// its first tables from another process: they are there for the connection
// that is open, and still in the file when it is closed.
require __DIR__ . '/ask.php';
$file = "$argv[1]/new.db";
$made = ['CREATE TABLE theirs(a)', "INSERT INTO theirs VALUES('one'), ('two')", 'CREATE TABLE more(b)'];
function begin(string $how, string $mode, string $title): void
{
    global $file;
    foreach (glob("$file*") as $f) unlink($f);
    if ($how === 'empty') touch($file);
    echo "-- $how, $mode: $title\n";
}
function other(string ...$steps): void
{
    global $file;
    stream_get_contents(start_process($file, 0, ...$steps));
}
function left(): void
{
    global $file;
    clearstatcache();
    echo '  ', filesize($file) > 0 ? 'has pages' : 'EMPTY', "\n";
    process($file, 'SELECT count(*), max(a), (SELECT group_concat(name) FROM sqlite_master) FROM theirs', 'PRAGMA integrity_check');
}
foreach (['missing', 'empty'] as $how) foreach (['delete', 'wal'] as $mode) {
    $steps = $mode === 'wal' ? ['PRAGMA journal_mode = wal', ...$made] : $made;

    foreach (['PDO', 'SQLite3'] as $class) {
        begin($how, $mode, "$class, closed without a statement");
        $d = $class === 'PDO' ? new PDO("sqlite:$file") : new SQLite3($file);
        other(...$steps);
        $d = null;
        left();
    }

    begin($how, $mode, 'closed after a look before');
    $d = new PDO("sqlite:$file");
    ask($d, 'SELECT count(*) FROM sqlite_master');
    other(...$steps);
    $d = null;
    left();

    begin($how, $mode, 'left to the end of its script');
    $script = '$d = new PDO("sqlite:$argv[1]"); $d->query("SELECT 1 FROM sqlite_master")->fetchAll(); touch("$argv[1].ready"); fgets(STDIN);';
    $p = proc_open([PHP_BINARY, '-d', 'memory_limit=1G', '-r', $script, '--', $file], [['pipe', 'r']], $pipes);
    while (!file_exists("$file.ready")) {
        usleep(1000);
        clearstatcache();
    }
    other(...$steps);
    fwrite($pipes[0], "\n");
    proc_close($p);
    left();

    begin($how, $mode, 'read');
    $d = new PDO("sqlite:$file");
    $before = $d->prepare('SELECT name FROM sqlite_master ORDER BY 1');
    $before->execute();
    echo '  ', show($before->fetchAll(PDO::FETCH_COLUMN)), "\n";
    other(...$steps);
    $before->execute();
    echo '  ', show($before->fetchAll(PDO::FETCH_COLUMN)), "\n";
    ask($d, 'SELECT a FROM theirs', 'PRAGMA journal_mode');
    other("INSERT INTO theirs VALUES('three')");
    ask($d, 'SELECT a FROM theirs');
    $before = $d = null;
    left();

    begin($how, $mode, 'written to');
    $d = new PDO("sqlite:$file");
    ask($d, 'SELECT count(*) FROM sqlite_master');
    other(...$steps);
    ask($d, 'CREATE TABLE ours(c)', "INSERT INTO ours VALUES('ours')", "INSERT INTO theirs VALUES('three')");
    process($file, 'SELECT * FROM ours', 'SELECT * FROM theirs', 'DROP TABLE more');
    ask($d, 'SELECT * FROM more', 'CREATE TABLE more(b)');
    $d = null;
    left();

    begin($how, $mode, 'written to by a statement from before');
    $d = new PDO("sqlite:$file");
    $before = $d->prepare('CREATE TABLE IF NOT EXISTS theirs(other)');
    other(...$steps);
    $before->execute();
    $before = null;
    ask($d, 'SELECT * FROM theirs');
    $d = null;
    left();

    begin($how, $mode, 'in a transaction');
    $d = new PDO("sqlite:$file");
    $d->beginTransaction();
    other(...$steps);
    ask($d, 'SELECT * FROM theirs', 'CREATE TABLE ours(c)');
    $d->commit();
    $d = null;
    left();

    begin($how, $mode, 'two connections');
    $d = new PDO("sqlite:$file");
    $e = new SQLite3($file);
    other(...$steps);
    ask($d, 'CREATE TABLE ours(c)');
    var_dump($e->querySingle('SELECT count(*) FROM sqlite_master'), $e->exec("INSERT INTO ours VALUES(1)"));
    $d = null;
    $e->close();
    left();
}

begin('missing', 'delete', 'user_version');
$d = new PDO("sqlite:$file");
ask($d, 'SELECT count(*) FROM sqlite_master');
other('PRAGMA user_version = 7', ...$made);
ask($d, 'PRAGMA user_version', 'SELECT * FROM theirs', 'CREATE TABLE ours(c)');
$d = null;
left();

begin('missing', 'delete', 'something else');
$d = new PDO("sqlite:$file");
file_put_contents($file, str_repeat('no database ', 100));
ask($d, 'SELECT count(*) FROM sqlite_master', 'CREATE TABLE ours(c)');
$d = null;
clearstatcache();
var_dump(filesize($file));
