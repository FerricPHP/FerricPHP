<?php
// Statements behind an empty one (`;`, a comment and `;`): each runs once, and is checked as without it.
$dir = $argv[1] ?? sys_get_temp_dir();
mkdir("$dir/in"); mkdir("$dir/out"); ini_set('open_basedir', "$dir/in");
foreach (['', ';', ' ; ', "/* a */ ; -- b\n ;"] as $i => $x) {
    echo '== ', json_encode($x), "\n";
    $d = new PDO("sqlite:$dir/in/w$i"); $d->exec('create table t(a); insert into t values(1), (2)');
    foreach (["vacuum into '$dir/in/v$i'", "vacuum into '$dir/out/v$i'", "attach '$dir/out/a$i' as z", 'pragma encoding = "UTF-8"', 'drop table if exists x.t', 'delete from t order by a limit 1', 'vacuum', 'pragma journal_mode = delete',
        'create  table u(a /* c */)', "select sql from sqlite_master where name = 'u'", "create trigger r after insert on t begin -- c\n select 1; select 2; end; -- d", 'pragma writable_schema = 1', "delete from sqlite_master where name = 'u'", 'select name from sqlite_master'] as $q) {
        foreach (['query', 'exec'] as $how) {
            if ($how === 'exec' && !preg_match('~/out/~', $q)) continue;
            try { $r = @$d->$how("$x$q"); $r = json_encode($r instanceof PDOStatement ? $r->fetchAll(PDO::FETCH_NUM) : $r); } catch (PDOException $e) { $r = $e->errorInfo[1] . ' ' . $e->errorInfo[2]; }
            echo "$how ", str_replace($dir, '', $q), ": $r\n";
        }
    }
    $d = null;
    $d = new SQLite3(':memory:'); $d->exec("{$x}create table t(a);{$x}insert into t values(1);{$x} insert into t values(2) -- c"); $s = $d->prepare("{$x}select group_concat(a) from t; -- d");
    var_dump($s->getSQL(), $s->execute()->fetchArray(SQLITE3_NUM)[0]);
}
