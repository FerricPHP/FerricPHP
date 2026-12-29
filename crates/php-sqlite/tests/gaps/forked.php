<?php
// A connection that is open when the process forks, and one the child opens:
// children write beside the parent and end, by themselves or killed, and the
// parent goes on.
chdir($argv[1]);
$open = function (string $f): PDO {
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 60]);
    $d->exec('pragma synchronous = off');
    return $d;
};
$add = function (PDO $d, string $who, int $n): void {
    for ($i = 0; $i < $n; $i++) {
        $d->exec('begin immediate');
        $v = $d->query('select v from n')->fetchColumn();
        $d->exec('update n set v = ' . ($v + 1));
        $d->exec("insert into l values('$who', $i)");
        $d->exec('commit');
    }
};
foreach (['delete', 'wal'] as $mode) foreach (['inherited', 'new'] as $which) foreach (['ends', 'killed'] as $how) {
    $f = "$mode-$which-$how.db";
    $d = $open($f);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table n(v); insert into n values(0); create table l(who, i)');
    $children = [];
    for ($k = 0; $k < 2; $k++) {
        $p = pcntl_fork();
        if ($p === 0) {
            $c = $which === 'new' ? $open($f) : $d;
            $add($c, "child$k", 20);
            if ($how === 'killed') {
                $c->exec('begin immediate; update n set v = -1');
                posix_kill(getmypid(), SIGKILL);
            }
            $c = $d = null;
            exit(0);
        }
        $children[] = $p;
    }
    $add($d, 'parent', 20);
    foreach ($children as $p) pcntl_waitpid($p, $status);
    $add($d, 'after', 5);
    $rows = $d->query('select who, count(*) from l group by who')->fetchAll(PDO::FETCH_KEY_PAIR);
    echo "$mode, $which, $how: ", $d->query('select v from n')->fetchColumn(), ' ', json_encode($rows), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
    $d = null;
    echo '  ', implode(' ', glob("$f*")), "\n";
}
