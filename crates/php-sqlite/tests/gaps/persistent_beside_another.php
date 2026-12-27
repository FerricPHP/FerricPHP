<?php // A persistent connection beside an ordinary one: the process ends in order.
require __DIR__ . '/ask.php';
$f = escapeshellarg("$argv[1]/a.db");
$code = 'foreach (["other", "persistent"] as $k) $$k = new PDO($k === "other" ? "sqlite::memory:" : "sqlite:$argv[1]", null, null, [PDO::ATTR_PERSISTENT => $k === "persistent"]); $persistent->exec("create table t(a)"); echo "done\n";';
exec(escapeshellarg(PHP_BINARY) . ' -d memory_limit=1G -r ' . escapeshellarg($code) . " $f 2>&1", $out, $status);
echo implode("\n", $out), "\nstatus $status\n";
