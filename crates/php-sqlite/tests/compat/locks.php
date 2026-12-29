<?php // Who may read and write while another connection does, in this process and in another one.
if (($argv[2] ?? '') === 'other') {
    // Another process: runs the lines it reads as statements.
    $d = new PDO("sqlite:$argv[1]", null, null, [PDO::ATTR_TIMEOUT => 0]);
    while (($line = fgets(STDIN)) !== false) echo run($d, json_decode($line)), "\n";
    exit;
}
function run(PDO $d, string $sql): string {
    try {
        if ($sql === 'close') return $GLOBALS['open'] = 'closed';
        if ($sql === 'fetch') { $GLOBALS['open'] = $d->query('select a from t'); return $GLOBALS['open']->fetchColumn(); }
        $r = $d->query($sql);
        return $r->columnCount() ? json_encode($r->fetchAll(PDO::FETCH_COLUMN)) : 'ok';
    } catch (PDOException $e) {
        return $e->getMessage();
    }
}
class Other {
    private $pipes, $process;
    function __construct(string $f) {
        $command = [PHP_BINARY, ...(php_ini_loaded_file() ? [] : ['-n']), '-d', 'memory_limit=1G', __FILE__, $f, 'other'];
        $this->process = proc_open($command, [['pipe', 'r'], ['pipe', 'w']], $this->pipes);
    }
    function run(string $sql): string {
        fwrite($this->pipes[0], json_encode($sql) . "\n");
        return rtrim(fgets($this->pipes[1]));
    }
    function end(): void {
        array_map('fclose', $this->pipes);
        proc_close($this->process);
    }
}
$steps = [
    'a reader keeps a writer out' => ['a begin', 'a select a from t', 'b insert into t values(1)', 'b select a from t', 'a commit', 'b insert into t values(1)', 'a select a from t'],
    'a writer lets others read' => ['b begin immediate', 'a select a from t', 'a insert into t values(2)', 'a begin immediate', 'b insert into t values(3)', 'a select a from t', 'b select a from t', 'b commit', 'a select a from t'],
    'nobody reads beside an exclusive one' => ['b begin exclusive', 'a select a from t', 'a pragma foreign_keys=1', 'a pragma foreign_keys', 'a begin', 'a select a from t', 'a rollback', 'b rollback', 'a select a from t'],
    'a commit that has to wait can be tried again' => ['a begin', 'a select a from t', 'b begin', 'b insert into t values(4)', 'b commit', 'b insert into t values(5)', 'c select a from t', 'a select a from t', 'a commit', 'b commit', 'c select a from t', 'a commit'],
    'two that read and want to write' => ['a begin', 'a select a from t', 'b begin', 'b select a from t', 'a insert into t values(6)', 'b insert into t values(7)', 'a commit', 'b rollback', 'a commit', 'b select a from t'],
    'a statement that is not at its end' => ['a fetch', 'b insert into t values(8)', 'a close', 'b insert into t values(8)', 'b fetch', 'b insert into t values(9)', 'a insert into t values(10)', 'b close', 'a insert into t values(10)', 'a select a from t'],
    'the schema of another one' => ['a create table u(x)', 'b select * from u', 'b alter table u add column y default 5', 'a insert into u(x) values(1)', 'a select y from u', 'b begin', 'a create table w(z)', 'a insert into w values(1)', 'b select z from w', 'b commit', 'a drop table u', 'b select x from u', 'b create table u(only)', 'a select only from u'],
    'nothing written' => ['a begin', 'a select a from t', 'b begin immediate', 'b commit', 'b begin immediate', 'b update t set a = 1 where a = 99', 'b commit', 'b pragma user_version=7', 'b commit', 'b rollback', 'b update t set a = 1 where a = 99', 'b select count(*) from t', 'a rollback', 'b begin', 'b pragma user_version=7', 'b commit', 'a pragma user_version'],
    'savepoints' => ['a savepoint one', 'a insert into t values(11)', 'a savepoint two', 'a insert into t values(12)', 'a rollback to two', 'b insert into t values(13)', 'b select max(a) from t', 'a release two', 'a release one', 'b select max(a) from t'],
    'a smaller file' => ['a insert into w values(zeroblob(50000))', 'b select length(z) from w', 'b delete from w', 'b vacuum', 'a select count(*) from w', 'a insert into w values(2)', 'b select z from w', 'b pragma integrity_check'],
    'journal modes' => ['a pragma journal_mode=persist', 'a insert into t values(14)', 'b select max(a) from t', 'b pragma journal_mode=truncate', 'b insert into t values(15)', 'a insert into t values(16)', 'a pragma journal_mode=delete', 'b select max(a) from t', 'a pragma journal_mode'],
];
foreach (['inside', 'outside'] as $where) {
    $f = "$argv[1]/$where.db";
    $connect = fn() => new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $a = $connect();
    // The other ones open the file before there is a database in it.
    $b = $where === 'inside' ? $connect() : new Other($f);
    $c = $where === 'inside' ? $connect() : new Other($f);
    if ($where === 'outside') echo $b->run('select count(*) from sqlite_master'), "\n";
    // It reads the file for a moment when it opens it.
    if ($where === 'outside') $c->run('select 1');
    $a->exec('create table t(a)');
    foreach ($steps as $name => $list) {
        echo "$where: $name\n";
        foreach ($list as $step) {
            [$who, $sql] = explode(' ', $step, 2);
            $who = ['a' => $a, 'b' => $b, 'c' => $c][$who];
            echo "  $step: ", $who instanceof PDO ? run($who, $sql) : $who->run($sql), "\n";
        }
    }
    if ($where === 'outside') { $b->end(); $c->end(); }
    $a = $b = $c = $who = $open = null;
    echo implode(' ', array_map('basename', glob("$f*"))), "\n";
}
