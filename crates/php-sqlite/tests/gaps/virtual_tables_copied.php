<?php // backup(), VACUUM and VACUUM INTO of full-text and R*Tree tables: each copy is whole, and can be changed.
$db = new SQLite3(':memory:');
$db->exec("CREATE VIRTUAL TABLE v USING fts5(a); INSERT INTO v VALUES('one two'), ('two');
    CREATE VIRTUAL TABLE w USING fts4(a); INSERT INTO w VALUES('one two'), ('two');
    CREATE TABLE t(id INTEGER PRIMARY KEY, a); INSERT INTO t VALUES(1, 'one');
    CREATE VIRTUAL TABLE x USING fts5(a, content=t, content_rowid=id); INSERT INTO x(x) VALUES('rebuild');
    CREATE VIRTUAL TABLE r USING rtree(a, b, c); INSERT INTO r VALUES(1, 2, 3)");
function look(SQLite3 $db, string $name): void
{
    echo $name, ': ', $db->querySingle('PRAGMA integrity_check'), ' ', $db->querySingle('SELECT rtreecheck(\'r\')'), "\n";
    foreach (['v', 'w', 'x'] as $t) {
        foreach (["INSERT INTO $t($t) VALUES('integrity-check')", "INSERT INTO $t(rowid, a) VALUES(9, 'one nine')", "DELETE FROM $t WHERE rowid = 2", "INSERT INTO $t($t) VALUES('integrity-check')"] as $sql) {
            @$db->exec($sql);
            echo '  ', $sql, ': ', $db->lastErrorMsg(), "\n";
        }
        if ($t != 'x') echo '  ', $db->querySingle("SELECT group_concat(rowid) FROM $t WHERE $t MATCH 'one'"), "\n";
    }
}
$copy = new SQLite3(':memory:');
$copy->exec('CREATE VIRTUAL TABLE v USING fts4(z); INSERT INTO v VALUES(1)');
var_dump($db->backup($copy));
look($copy, 'backup()');
$file = $argv[1] . '/into.db';
$db->exec("VACUUM INTO '$file'");
$copy = new SQLite3($file);
look($copy, 'VACUUM INTO');
$copy->exec('VACUUM');
look($copy, 'VACUUM');
$copy->close();
look($db, 'the first one');
