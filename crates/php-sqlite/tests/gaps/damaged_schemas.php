<?php // sqlite_schema with a row that is not sound: the file opens, and what needs the schema fails, or does what it can with writable_schema
ini_set('sqlite3.defensive', 0);
$dir = $argv[1];
foreach (['sql = NULL', "sql = 'CREATE TABLE t(a'", "sql = 'nonsense'", 'rootpage = 99', 'rootpage = NULL', "rootpage = 'x'", 'rootpage = 0', "type = 'foo'", 'type = NULL', 'name = NULL', "tbl_name = 'zz'", "name = 'zz'", "sql = ''", "sql = 'CREATE INDEX t ON u(a)'", "sql = 'SELECT 1'", "sql = 7", "sql = x'00'", "sql = 'CREATE VIEW t AS SELECT 1'", 'rootpage = -1', 'rootpage = 2.5', 'rootpage = 3'] as $i => $set) foreach (['t', 'i', 'v', 'g', 'sqlite_autoindex_q_1'] as $of) {
  $f = "$dir/$i$of.db"; @unlink($f);
  $d = new SQLite3($f); $d->exec("CREATE TABLE t(a, b); INSERT INTO t VALUES(1, 2); CREATE TABLE q(k UNIQUE); INSERT INTO q VALUES(5); CREATE INDEX i ON t(a); CREATE VIEW v AS SELECT 7; CREATE TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END; PRAGMA writable_schema = 1; UPDATE sqlite_schema SET $set WHERE name = '$of'");
  $d->close();
  echo "$of $set\n";
  try { $d = new SQLite3($f); } catch (Exception $e) { echo '  open: ', $e->getMessage(), "\n"; continue; }
  foreach (['SELECT 1', 'SELECT * FROM t', 'SELECT * FROM q', 'SELECT * FROM v', 'INSERT INTO t VALUES(3, 4)', 'SELECT b FROM t WHERE a = 1', 'CREATE TABLE n(x)', 'SELECT type, name, rootpage, sql FROM sqlite_schema', 'PRAGMA integrity_check', 'DROP TABLE t', 'VACUUM', 'PRAGMA writable_schema = 1', 'SELECT * FROM t'] as $q) {
    // (Of two tables with one root page, VACUUM of a library with SECURE_DELETE misses the one that DROP has zeroed. SQLite without that option doesn't.)
    if ($q === 'VACUUM' && "$of $set" === 't rootpage = 3') continue;
    $r = @$d->query($q); $out = '';
    if (!$r) $out = $d->lastErrorCode() . ' ' . $d->lastErrorMsg();
    else while ($r->numColumns() && $x = @$r->fetchArray(SQLITE3_NUM)) $out .= json_encode($x) . ' ';
    echo "  $q: ", strlen($out) > 300 ? substr($out, 0, 300) : $out, "\n";
  }
}
