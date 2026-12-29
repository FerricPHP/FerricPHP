<?php // Two connections with files attached, the same file under two names too, beside open queries and refused statements, in both journal modes.
$cases = [
    'a transaction that reads another name of the file' => [
        "1 ATTACH 'a.db' AS p",
        "1 OPEN main",
        "1 BEGIN",
        "0 ATTACH 'a.db' AS p",
        "1 COUNT main.t",
        "0 INSERT p.t(v) VALUES(7)",
        "0 INSERT p.t(v) VALUES(8)",
        "0 COUNT p.t",
        "0 COUNT main.t",
        "1 CLOSE",
        "1 COMMIT",
        "0 COUNT p.t",
        "0 INSERT p.t(v) VALUES(9)",
        "1 COUNT main.t",
    ],
    'a write to main beside a query of its other name' => [
        "0 INSERT x VALUES(1)",
        "0 ATTACH 'a.db' AS p",
        "0 OPEN p",
        "0 INSERT main.t(v) VALUES(7)",
        "0 CHANGES",
        "0 BEGIN",
    ],
    'the same beside another connection too' => [
        "0 INSERT x VALUES(1)",
        "0 OPEN main",
        "1 OPEN main",
        "0 INSERT main.t(v) VALUES(7)",
        "0 CHANGES",
        "0 ATTACH 'b.db' AS p",
        "0 INSERT x VALUES(1)",
        "0 INSERT main.t(v) VALUES(7)",
        "0 CHANGES",
        "0 CREATE TABLE main.n(a)",
        "0 BEGIN",
    ],
    'changes() after a refused write' => [
        "0 INSERT x VALUES(1)",
        "1 BEGIN IMMEDIATE",
        "0 INSERT t(v) VALUES(7)",
        "0 CHANGES",
        "0 INSERT x VALUES(1)",
        "1 COMMIT",
        "0 CHANGES",
    ],
    'a write by another name beside a query of main' => [
        "0 OPEN main",
        "0 ATTACH 'a.db' AS p",
        "0 INSERT p.t(v) VALUES(7)",
        "1 COUNT t",
        "1 INSERT t(v) VALUES(3)",
    ],
    'main beside a query of another file' => [
        "0 ATTACH 'b.db' AS p",
        "0 COUNT main.t",
        "0 OPEN p",
        "1 INSERT t(v) VALUES(5)",
        "0 INSERT main.t(v) VALUES(6)",
        "0 FETCH",
        "0 COUNT main.t",
        "1 CREATE TABLE z(a)",
        "0 INSERT main.t(v) VALUES(6)",
        "0 FETCH",
        "0 COUNT main.z",
    ],
    'main beside a query of its other name' => [
        "0 ATTACH 'a.db' AS p",
        "0 INSERT main.t(v) VALUES(6)",
        "0 OPEN p",
        "1 INSERT t(v) VALUES(5)",
        "0 INSERT main.t(v) VALUES(6)",
        "0 FETCH",
        "0 COUNT main.t",
        "0 COUNT p.t",
    ],
    'a new schema beside a query' => [
        "1 OPEN main",
        "1 ATTACH 'a.db' AS p",
        "0 CREATE TABLE n(a)",
        "1 COUNT p.t",
        "1 FETCH",
        "1 FETCH",
    ],
    'attached beside a query' => [
        "1 OPEN main",
        "1 ATTACH 'b.db' AS p",
        "1 INSERT p.t(v) VALUES(5)",
        "1 FETCH",
        "1 ATTACH 'a.db' AS q",
        "1 FETCH",
        "1 FETCH",
    ],
    'attached once more beside a query' => [
        "1 ATTACH 'a.db' AS p",
        "1 INSERT p.t(v) VALUES(5)",
        "1 OPEN main",
        "1 ATTACH 'a.db' AS q",
        "1 FETCH",
        "1 COUNT q.t",
        "1 FETCH",
    ],
    'a commit after ATTACH and DETACH' => [
        "1 ATTACH 'a.db' AS p",
        "1 BEGIN",
        "1 CREATE TABLE p.n(a)",
        "1 ATTACH 'a.db' AS q",
        "1 DETACH q",
        "1 COMMIT",
    ],
    'a commit after ATTACH' => [
        "1 ATTACH 'a.db' AS p",
        "1 BEGIN",
        "1 CREATE TABLE p.n(a)",
        "1 ATTACH 'a.db' AS q",
        "1 COMMIT",
    ],
    'a commit after DETACH' => [
        "1 ATTACH 'a.db' AS p",
        "1 ATTACH 'a.db' AS q",
        "1 BEGIN",
        "1 CREATE TABLE p.n(a)",
        "1 DETACH q",
        "1 COMMIT",
    ],
    'a schema change after a refused commit' => [
        "1 ATTACH 'a.db' AS p",
        "1 BEGIN",
        "1 INSERT p.t(v) VALUES(5)",
        "0 OPEN main",
        "1 COMMIT",
        "1 CREATE TABLE p.n(a)",
        "0 CLOSE",
        "1 COMMIT",
    ],
    'main after a refused DETACH' => [
        "1 ATTACH 'a.db' AS p",
        "1 OPEN p",
        "1 BEGIN",
        "1 DETACH p",
        "0 INSERT t(v) VALUES(7)",
        "1 COUNT main.t",
        "1 COUNT p.t",
        "1 COMMIT",
    ],
    'an attached file while main is locked' => [
        "1 ATTACH 'b.db' AS p",
        "1 BEGIN",
        "1 INSERT p.t(v) VALUES(5)",
        "0 BEGIN EXCLUSIVE",
        "1 INSERT p.t(v) VALUES(6)",
        "1 CREATE TABLE p.n(a)",
        "1 COUNT main.t",
        "0 COMMIT",
        "1 COUNT main.t",
        "1 COMMIT",
        "1 COUNT p.t",
    ],
    'BEGIN while main is locked' => [
        "1 ATTACH 'b.db' AS p",
        "0 BEGIN EXCLUSIVE",
        "1 BEGIN",
        "1 INSERT p.t(v) VALUES(5)",
        "1 DETACH p",
        "1 COMMIT",
        "1 DETACH p",
        "0 COMMIT",
    ],
    'a query goes on after ATTACH' => [
        "1 ATTACH 'a.db' AS p",
        "0 INSERT t(v) VALUES(7)",
        "1 OPEN p",
        "1 ATTACH 'a.db' AS q",
        "1 BEGIN",
        "1 FETCH",
        "1 FETCH",
    ],
    'a query of another file goes on after ATTACH' => [
        "1 ATTACH 'b.db' AS p",
        "0 INSERT t(v) VALUES(7)",
        "1 OPEN p",
        "1 ATTACH 'b.db' AS q",
        "1 FETCH",
        "1 FETCH",
    ],
];
$run = function (string $dir, string $mode, array $steps) {
    foreach (['a', 'b'] as $name) {
        $db = new PDO("sqlite:$dir/$name.db");
        $db->query("PRAGMA journal_mode = $mode")->fetchAll();
        $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, v); INSERT INTO t(v) VALUES(1), (2), (3)');
        $db = null;
    }
    foreach ([0, 1] as $i) {
        $c[$i] = new PDO("sqlite:$dir/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
        $c[$i]->exec('CREATE TEMP TABLE x(v)');
    }
    $open = [null, null];
    foreach ($steps as $step) {
        $i = (int) $step;
        [$verb, $rest] = explode(' ', substr($step, 2), 2) + [1 => ''];
        try {
            if ($verb == 'OPEN') {
                $open[$i] = $c[$i]->query("SELECT id, v FROM $rest.t");
            }
            $said = match ($verb) {
                'OPEN', 'FETCH' => json_encode($open[$i]->fetch(PDO::FETCH_NUM)),
                'CLOSE' => json_encode($open[$i] = null),
                'CHANGES' => $c[$i]->query('SELECT changes()')->fetchColumn(),
                'COUNT' => $c[$i]->query("SELECT count(*) FROM $rest")->fetchColumn(),
                'INSERT' => $c[$i]->exec("INSERT INTO $rest"),
                default => $c[$i]->exec("$verb $rest"),
            };
        } catch (PDOException $e) {
            $said = $e->getMessage();
        }
        echo "  $step: $said\n";
    }
    $open = $c = null;
    $db = new PDO("sqlite:$dir/a.db");
    echo '  the file: ', $db->query('SELECT group_concat(v) FROM t')->fetchColumn(), ', ', $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
};
chdir($argv[1]);
foreach (['delete', 'wal'] as $mode) {
    foreach ($cases as $name => $steps) {
        echo "$mode: $name\n";
        $dir = "$argv[1]/" . crc32("$mode $name");
        mkdir($dir);
        chdir($dir);
        $run($dir, $mode, $steps);
    }
}
