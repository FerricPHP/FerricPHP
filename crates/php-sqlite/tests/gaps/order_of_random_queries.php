<?php
// The rows of random queries without a full ORDER BY, on random tables and indexes, come in the order of SQLite. Each seed has
// 60 queries; these are the ones that took the longest to get right. Any other seed can be given as the second argument.
foreach (isset($argv[2]) ? [(int)$argv[2]] : [1, 9, 10, 28, 31, 36, 44, 59, 61, 67, 76, 77, 80, 90, 104, 108, 114, 117, 136, 145] as $seed) random_queries($seed);

function random_queries(int $seed): void {
mt_srand($seed); $kind = 'all'; echo "== $seed\n";
$pick = fn(array $a) => $a[mt_rand(0, count($a) - 1)]; $chance = fn($p) => mt_rand(1, 100) <= $p;
$d = new SQLite3(':memory:'); @$d->enableExceptions(false);
$cols = ['a', 'b', 'c', 'd']; $tables = ['t', 'u', 'v']; $ddl = [];
foreach ($tables as $t) {
  $defs = []; $types = ['INT', 'TEXT', '', 'REAL', 'CHAR(40)']; $pk = mt_rand(0, 5);
  foreach ($cols as $i => $c) $defs[] = "$c " . ($pk == 0 && $i == 0 ? 'INTEGER PRIMARY KEY' : $pick($types) . ($chance(15) ? ' NOT NULL DEFAULT 0' : '') . ($chance(12) && $pk != 0 ? ' UNIQUE' : '') . ($chance(8) ? ' COLLATE NOCASE' : ''));
  $ddl[] = "CREATE TABLE $t(" . implode(', ', $defs) . ($pk == 1 ? ', PRIMARY KEY(a, b)) WITHOUT ROWID' : ')');
  for ($n = mt_rand(0, 3), $i = 0; $i < $n; $i++) { $k = $cols; shuffle($k); $k = array_slice($k, 0, mt_rand(1, 3));
    $ddl[] = 'CREATE ' . ($chance(10) ? 'UNIQUE ' : '') . "INDEX {$t}i$i ON $t(" . implode(', ', array_map(fn($c) => $c . ($chance(20) ? ' DESC' : ''), $k)) . ')' . ($chance(10) ? ' WHERE ' . $pick($cols) . ' > 2' : ''); }
  $rows = []; for ($r = mt_rand(3, 30), $i = 0; $i < $r; $i++) $rows[] = '(' . implode(',', array_map(fn($c) => $chance(5) ? 'NULL' : ($chance(20) ? "'x" . mt_rand(0, 6) . "'" : mt_rand(0, 9)), $cols)) . ')';
  $ddl[] = "INSERT OR IGNORE INTO $t VALUES" . implode(',', $rows); }
if ($chance(40)) $ddl[] = 'ANALYZE';
$ddl[] = 'CREATE VIEW w AS SELECT a, b, c + 0 AS e FROM u WHERE d IS NOT NULL';
foreach ($ddl as $q) { @$d->exec($q); }
$value = fn() => $chance(20) ? "'x" . mt_rand(0, 6) . "'" : ($chance(5) ? 'NULL' : mt_rand(0, 9));
$term = function ($ts) use ($pick, $chance, $value, $cols, &$term) { $t = $pick($ts); $c = "$t." . $pick($cols);
  switch (mt_rand(0, 11)) { case 0: case 1: case 2: return "$c = " . $value(); case 3: return "$c > " . $value(); case 4: return "$c <= " . $value(); case 5: return "$c BETWEEN " . mt_rand(0, 4) . ' AND ' . mt_rand(4, 9);
    case 6: return "$c IN (" . implode(',', array_map(fn() => $value(), range(1, mt_rand(1, 4)))) . ')'; case 7: return "$c IS NULL"; case 8: return "$c IS NOT NULL"; case 9: return '(' . $term($ts) . ' OR ' . $term($ts) . ')'; case 10: return "$c IN (SELECT " . $pick($cols) . ' FROM ' . $pick(['t', 'u', 'v']) . ($chance(50) ? ' WHERE ' . $pick($cols) . ' > 3' : '') . ')'; default: return "$c <> " . $value(); } };
for ($i = 0; $i < 60; $i++) { $n = $kind === 'one' ? 1 : mt_rand(1, 3); $ts = []; $from = '';
  for ($k = 0; $k < $n; $k++) { $a = 'xyz'[$k]; $ts[] = $a; $t = $pick($tables);
    if (!$k) { $from = "$t $a"; continue; }
    $on = $chance(85) ? ' ON ' . $pick(array_slice($ts, 0, $k)) . '.' . $pick($cols) . ($chance(85) ? ' = ' : ' < ') . "$a." . $pick($cols) . ($chance(20) ? ' AND ' . $term([$a]) : '') : '';
    $from .= ($on && $chance(30) ? ' LEFT JOIN' : ($chance(10) ? ' CROSS JOIN' : ' JOIN')) . " $t $a$on"; }
  $w = []; for ($k = mt_rand(0, 2); $k > 0; $k--) $w[] = $term($ts); $where = $w ? ' WHERE ' . implode(' AND ', $w) : '';
  $sel = []; for ($k = mt_rand(1, 3); $k > 0; $k--) $sel[] = $pick($ts) . '.' . $pick($cols); $s = implode(', ', $sel); $c = $pick($ts) . '.' . $pick($cols); $c2 = $pick($ts) . '.' . $pick($cols);
  $limit = $chance(15) ? ' LIMIT ' . mt_rand(1, 6) : '';
  $q = match (mt_rand(0, 7)) { 0, 1, 2 => "SELECT $s FROM $from$where$limit", 3 => "SELECT DISTINCT $s FROM $from$where$limit", 4 => "SELECT $c, count(*), group_concat($c2) FROM $from$where GROUP BY $c", 5 => "SELECT $s FROM $from$where ORDER BY $c" . ($chance(40) ? ' DESC' : '') . $limit, 6 => "SELECT $s, $c FROM $from$where ORDER BY $c, $c2$limit", 7 => "SELECT group_concat($c), " . $pick(['min', 'max']) . "($c2) FROM $from$where" };
  $r = @$d->query($q); echo "$q: "; if (!$r) { echo $d->lastErrorMsg(), "\n"; continue; } $out = ''; $m = 0; while ($row = $r->fetchArray(SQLITE3_NUM)) { $out .= ' ' . implode('/', array_map(fn($v) => $v ?? 'N', $row)); $m++; } echo strlen($out) > 400 ? substr($out, 0, 300) . " ... $m " . md5($out) : $out, "\n"; }
}
