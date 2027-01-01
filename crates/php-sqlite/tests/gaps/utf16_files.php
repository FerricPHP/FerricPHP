<?php // A file in UTF-16, which C wrote: opened, attached, and put in the place of an empty one under an open connection.
require __DIR__ . '/ask.php';
chdir($argv[1]);
$f = 'c.db';
file_put_contents($f, gzuncompress(base64_decode((require __DIR__ . '/../compat/files.php')['utf16'])));
foreach (['UTF-16', 'UTF-16le', 'utf16be'] as $enc) {
    $d = new PDO('sqlite::memory:');
    ask($d, "PRAGMA encoding = '$enc'", 'PRAGMA encoding', 'CREATE TABLE t(a)', "PRAGMA encoding = 'UTF-8'", 'PRAGMA encoding');
}
$all = ['PRAGMA encoding', 'SELECT type, name, sql FROM sqlite_schema', 'SELECT * FROM t LIMIT 5', 'PRAGMA integrity_check'];
ask(new PDO("sqlite:$f", null, null, [Pdo\Sqlite::ATTR_OPEN_FLAGS => Pdo\Sqlite::OPEN_READONLY]), ...$all);
$s = new SQLite3($f, SQLITE3_OPEN_READONLY);
echo json_encode($s->querySingle('SELECT * FROM t', true)), ' ', $s->querySingle('SELECT count(*) FROM t'), "\n";
$s = new SQLite3(':memory:');
echo json_encode(@$s->exec("PRAGMA encoding = 'UTF-16le'; CREATE TABLE t(a)")), ' ', $s->querySingle('PRAGMA encoding'), "\n";
foreach (['UTF-8', 'UTF-16le', 'UTF-16be'] as $enc) {
    $d = new PDO('sqlite::memory:');
    ask($d, "PRAGMA encoding = '$enc'", "ATTACH '$f' AS x", 'SELECT count(*) FROM x.t', 'PRAGMA x.encoding', 'PRAGMA encoding');
}
foreach ([false, true] as $read) {
    $g = 'g.db';
    @unlink($g);
    $late = new PDO("sqlite:$g");
    if ($read) ask($late, 'SELECT * FROM sqlite_schema');
    copy($f, $g);
    ask($late, 'SELECT * FROM t LIMIT 2', 'CREATE TABLE u(a)', "INSERT INTO u VALUES('é')", 'SELECT hex(a) FROM u', 'PRAGMA integrity_check');
    $late = null;
}
// Two connections, and a third that vacuums into another file.
$one = new PDO("sqlite:$f"); $two = new PDO("sqlite:$f");
ask($one, 'CREATE TABLE IF NOT EXISTS w(k TEXT PRIMARY KEY, v) WITHOUT ROWID', "INSERT INTO w VALUES('ж', 'Ā'), ('a', 1), ('Ā', 2)", 'SELECT * FROM w');
ask($two, 'SELECT * FROM w', "UPDATE w SET v = 'о' WHERE k = 'ж'", "VACUUM INTO 'into.db'");
ask($one, "SELECT * FROM w WHERE v = 'о'");
ask(new PDO("sqlite:into.db"), 'PRAGMA encoding', 'PRAGMA integrity_check', 'SELECT * FROM w', "SELECT k FROM w WHERE k > 'a'");
echo md5(serialize(array_map(fn($x) => bin2hex(substr(file_get_contents($x), 56, 4)), [$f, $g, "into.db"]))), "\n";
