<?php // SELECTs without a table: SQLite does not touch the file for them, whoever has it locked.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['delete', 'wal'] as $mode) {
    $d = new PDO("sqlite:$mode.db");
    $other = new PDO("sqlite:$mode.db");
    ask($d, "pragma journal_mode = $mode", 'create table t(a)', 'pragma busy_timeout = 0');
    foreach (['begin immediate; insert into t values(1)', 'commit', 'begin exclusive; insert into t values(2)', 'commit'] as $q) {
        echo "-- other: $q\n";
        $other->exec($q);
        ask($d, 'select 2 as a union select 1', 'select 2 as a union all select 1 order by a', 'select 1 except select 2', 'select 1 order by 1');
        if ($q === 'commit') ask($d, 'select count(*) from t', 'select a from t union select 9 order by 1 desc', 'begin', 'select 2 as a union select 1', 'select max(a) from t', 'commit');
    }
}
$other->exec("attach 'other.db' as o; create table o.u(b); insert into o.u values(2), (1), (2)");
ask($other, 'select distinct b from o.u order by b', 'select b from o.u union select 3', 'select group_concat(distinct b) from o.u');
