<?php // exit() and fatal errors in what the application gives SQLite to call: the script ends there
$file = "$argv[1]/e.db";
$script = "$argv[1]/e.php";
$start = '<?php
class G { function __construct(public $n) {} function __destruct() { echo "[$this->n]"; } }
function ends() { $g = new G("callback"); echo "(exit)"; exit(7); }
function attempt($do) { $g = new G("function"); try { $do(); echo "end of try,"; } catch (Throwable $e) { echo get_class($e), " ", $e->getMessage(), ","; } finally { echo "finally,"; } echo "after,"; }
$outside = new G("outside");
register_shutdown_function(function () { echo "[shutdown]"; });
$s = new SQLite3($argv[1]); $s->enableExceptions(true);
$p = new Pdo\Sqlite("sqlite:$argv[1]");
foreach ([$s, $p] as $d) {
    $d->createFunction("f", "ends"); $d->createCollation("c", fn($a, $b) => ends());
    $d->createAggregate("step", fn() => ends(), fn() => 1); $d->createAggregate("fini", fn() => 1, fn() => ends());
}
';
$sqlite3 = [
    'fetchArray' => '$q = $s->query("SELECT CASE a WHEN 2 THEN f(a) ELSE a END FROM t"); while ($r = $q->fetchArray()) echo $r[0], ",";',
    'query' => '$s->query("SELECT f(1)");',
    'querySingle' => '$s->querySingle("SELECT f(1)");',
    'exec' => '$s->exec("UPDATE t SET a = f(a); INSERT INTO t VALUES(3)");',
    'execute' => '$s->prepare("SELECT f(1)")->execute();',
    'step of an aggregate' => '$s->query("SELECT step(a) FROM t");',
    'end of an aggregate' => '$s->query("SELECT fini(a) FROM t");',
    'collation' => '$s->query("SELECT a FROM t ORDER BY CAST(a AS TEXT) COLLATE c");',
    'authorizer' => '$s->setAuthorizer("ends"); $s->prepare("SELECT a FROM t");',
    'warnings' => '@$s->enableExceptions(false); $s->exec("SELECT f(1)");',
    'warnings and a handler' => '@$s->enableExceptions(false); set_error_handler(function ($n, $m) { echo "handler $m,"; }); $s->exec("SELECT f(1)");',
    'exception, warnings and a handler' => '@$s->enableExceptions(false); $s->createFunction("f", function () { throw new Exception("own"); }); set_error_handler(function ($n, $m) { echo "handler $m,"; }); $s->exec("SELECT f(1)");',
    'transaction' => '$s->exec("BEGIN; INSERT INTO t VALUES(3)"); $s->exec("DELETE FROM t WHERE f(a)");',
    'transaction, committed at the end' => '$s->exec("BEGIN; INSERT INTO t VALUES(3)"); register_shutdown_function(function () use ($s) { $s->exec("COMMIT"); }); $s->exec("DELETE FROM t WHERE f(a)");',
    'fatal error' => '$s->createFunction("f", function () { ini_set("memory_limit", "3M"); return str_repeat("x", 1 << 28); }); $s->query("SELECT f(1)");',
    'fatal error, warnings' => '@$s->enableExceptions(false); $s->createFunction("f", function () { ini_set("memory_limit", "3M"); return str_repeat("x", 1 << 28); }); $s->query("SELECT f(1)");',
];
$pdo = [
    'query' => '$p->query("SELECT f(1)");',
    'fetch' => '$q = $p->query("SELECT CASE a WHEN 2 THEN f(a) ELSE a END FROM t"); while ($r = $q->fetch()) echo $r[0], ",";',
    'end of an aggregate' => '$p->query("SELECT fini(a) FROM t");',
    'collation' => '$p->query("SELECT a FROM t ORDER BY CAST(a AS TEXT) COLLATE c");',
    'authorizer' => '$p->setAuthorizer("ends"); $p->prepare("SELECT a FROM t");',
    'warnings' => '$p->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_WARNING); $p->exec("SELECT f(1)");',
    'transaction' => '$p->beginTransaction(); $p->exec("INSERT INTO t VALUES(3)"); $p->exec("DELETE FROM t WHERE f(a)");',
    'fatal error, warnings' => '$p->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_WARNING); $p->createFunction("f", function () { ini_set("memory_limit", "3M"); return str_repeat("x", 1 << 28); }); $p->query("SELECT f(1)");',
];
foreach (['SQLite3' => $sqlite3, 'PDO' => $pdo] as $api => $cases) {
    foreach ($cases as $name => $code) {
        @unlink($file);
        $d = new SQLite3($file);
        $d->exec('CREATE TABLE t(a); INSERT INTO t VALUES(1), (2)');
        $d->close();
        file_put_contents($script, "{$start}attempt(function () use (\$s, \$p) { $code });\necho 'end of the script';\n");
        $options = ['memory_limit=1G', 'error_reporting=-1', 'display_errors=1', 'log_errors=0', 'html_errors=0', 'zend.exception_ignore_args=1'];
        $run = [PHP_BINARY, ...array_merge(...array_map(fn($o) => ['-d', $o], $options)), $script, $file];
        $process = proc_open($run, [1 => ['pipe', 'w'], 2 => ['redirect', 1]], $pipes);
        $output = str_replace("$argv[1]/", '', stream_get_contents($pipes[1]));
        $status = proc_close($process);
        $d = new SQLite3($file);
        echo "$api, $name: ", trim(preg_replace('/\n+/', "\n    ", $output)), "\n  status $status, ", $d->querySingle('SELECT count(*) FROM t'), " rows\n";
        $d->close();
    }
}
