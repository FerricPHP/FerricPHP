<?php // open_basedir holds for VACUUM INTO and ATTACH whatever bytes are before or after them.
chdir($argv[1]);
mkdir('in');
mkdir('out');
$all = [new PDO('sqlite:in/p.db'), new SQLite3('in/s.db')];
ini_set('open_basedir', "$argv[1]/in");
$n = 0;
foreach ($all as $d) {
    $d->exec('create table t(a)');
    foreach (["\x80", "\xff", "\xc3", "\xe2\x82", "\u{feff}"] as $byte) {
        foreach (["/*$byte*/", "-- $byte\n", "; /*$byte*/ ;", ''] as $before) {
            foreach (["vacuum into '%s'", "vacuum main into '%s'", "attach '%s' as x%d"] as $q) {
                foreach (['', " -- $byte"] as $after) {
                    $n++;
                    $sql = $before . sprintf($q, "$argv[1]/out/$n.db", $n) . $after;
                    try { @$d->exec($sql); } catch (PDOException) {}
                    try { $s = @$d->prepare($sql); $s && @$s->execute(); } catch (PDOException) {}
                }
            }
        }
    }
}
echo $n, " statements, files outside: ", trim(shell_exec('ls out | wc -l')), "\n";
