<?php // Searches in full-text tables of all kinds, in the language of their module, with the functions for their rows
foreach ([1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 17, 30, 55, 81, 89, 123] as $seed) {
mt_srand($seed); $n = 30; echo "== $seed: ";
$mods = ['fts5(a, b)', 'fts5(a, b, c, prefix="1 2")', "fts5(a, b, tokenize='porter unicode61')", 'fts5(a, b UNINDEXED, columnsize=0)', "fts5(a, tokenize='trigram')", 'fts4(a, b)', 'fts4(a, b, c, prefix="1,2")', 'fts4(a, b, tokenize=porter, order=desc)', 'fts3(a, b)', 'fts4(a, b, notindexed=b, matchinfo=fts3)', 'fts4(a, b, tokenize=unicode61)'];
$mod = $mods[mt_rand(0, count($mods) - 1)]; echo "$mod\n"; $five = $mod[3] == '5';
$d = new SQLite3(':memory:'); $d->exec("CREATE VIRTUAL TABLE t USING $mod");
$v = ['one','two','three','on','running','runs','t','One','twofold','ab','abc','bcd','été','x-y','a.b','four','five'];
$cols = preg_match_all('/\b[abc]\b(?= *[,)U])/', explode('tokenize', explode('prefix', $mod)[0])[0] . ')', $m) ? array_unique($m[0]) : ['a', 'b'];
$text = function () use ($v) { $o = ''; for ($i = mt_rand(0, mt_rand(0, 3) ? 9 : 60); $i > 0; $i--) $o .= $v[min(mt_rand(0, 16), mt_rand(0, 16))] . [' ', ' ', ' ', ' ', '. ', ', ', ": "][mt_rand(0, 6)]; return $o; };
$d->exec('BEGIN'); $at = mt_rand(0, 2);
for ($i = 1, $k = mt_rand(3, 40); $i <= $k; $i++) {
  $s = $d->prepare('INSERT INTO t(rowid, ' . implode(',', $cols) . ') VALUES(' . $i * mt_rand(1, 1) . str_repeat(',?', count($cols)) . ')');
  foreach ($cols as $c => $_) $s->bindValue($c + 1, mt_rand(0, 12) ? $text() : null); $s->execute();
  if ($at == 1 && mt_rand(0, 4) == 0) $d->exec('COMMIT; BEGIN');
  if (mt_rand(0, 6) == 0) $d->exec('DELETE FROM t WHERE rowid=' . mt_rand(1, $i));
  if (mt_rand(0, 9) == 0) $d->exec("UPDATE t SET a='one two three' WHERE rowid=" . mt_rand(1, $i));
}
if ($at) $d->exec('COMMIT');
if (mt_rand(0, 3) == 0) $d->exec("INSERT INTO t(t) VALUES('optimize')");
$q5 = function (int $depth) use (&$q5, $v, $cols): string {
  $w = fn() => ['one','two','three','on','t','running','run','ab','abc','zz','été','"one two"','"x-y"','"two three one"','""','four','five','"a.b"','b'][min(mt_rand(0, 18), mt_rand(0, 18))];
  $ph = function () use ($w) { $p = $w(); while (mt_rand(0, 5) == 0) $p .= [' + ', '+'][mt_rand(0, 1)] . $w(); return $p . (mt_rand(0, 4) ? '' : [' *', '*'][mt_rand(0, 1)]); };
  $r = mt_rand(0, $depth > 3 ? 5 : 15);
  if ($r < 5) return $ph();
  if ($r == 5) return '^' . (mt_rand(0, 1) ? ' ' : '') . $ph();
  if ($r == 6) return 'NEAR(' . $ph() . ' ' . $ph() . (mt_rand(0, 2) ? '' : ' ' . $ph()) . (mt_rand(0, 1) ? ', ' . mt_rand(0, 6) : '') . ')';
  if ($r == 7) return [$cols[0], 'b', '{a b}', '-a', '- {a}', '{b}', 'zz', '"a"'][mt_rand(0, 7)] . ' : ' . (mt_rand(0, 1) ? '(' . $q5($depth + 1) . ')' : $ph());
  if ($r < 10) return $q5($depth + 1) . ' ' . $ph();
  if ($r < 15) return $q5($depth + 1) . [' AND ', ' OR ', ' NOT ', ' OR ', ' AND '][$r - 10] . $q5($depth + 1);
  return mt_rand(0, 6) ? '(' . $q5($depth + 1) . ')' : ['(', ')', '"', ',', '*', 'AND', 'one AND', 'NEAR(one', ': one', 'a :', 'NEAR(one two, x)', 'foo(one)', 'one % two', '-one', 'one"'][mt_rand(0, 14)];
};
$q3 = function (int $depth) use (&$q3): string {
  $w = fn() => ['one','two','three','on','t','running','run','ab','abc','zz','été','"one two"','"x-y"','"two three one"','""','four','five','"tw* three"','x-y','^one','"^one two"','a:one','b:two','a:"one"','c:t','One'][min(mt_rand(0, 25), mt_rand(0, 25))] . (mt_rand(0, 6) ? '' : '*');
  $r = mt_rand(0, $depth > 3 ? 5 : 15);
  if ($r < 6) return $w();
  if ($r < 8) return $w() . [' NEAR ', ' NEAR/2 ', ' NEAR/0 ', ' NEAR/5 '][mt_rand(0, 3)] . $w() . (mt_rand(0, 2) ? '' : ' NEAR/1 ' . $w());
  if ($r < 10) return $q3($depth + 1) . ' ' . $w();
  if ($r < 15) return $q3($depth + 1) . [' AND ', ' OR ', ' NOT ', ' OR ', ' AND '][$r - 10] . $q3($depth + 1);
  return mt_rand(0, 6) ? '(' . $q3($depth + 1) . ')' : ['(', ')', '"', '*', 'AND', 'one AND', 'one NEAR', 'NEAR one', '(one) NEAR two', '((one two) OR three) NEAR one', '()', 'one ) two', "'", '-one', 'one"', 'OR one'][mt_rand(0, 15)];
};
$n5 = ['rank', 'bm25(t)', 'bm25(t, 3.0, 0.5)', "highlight(t, 0, '<', '>')", "highlight(t, 1, '[', ']')", "snippet(t, -1, '<', '>', '..', 5)", "snippet(t, 0, '<', '>', '..', 3)", "snippet(t, 1, '', '', '~', 64)", "snippet(t, -1, '<', '>', '..', 1)"];
$n3 = ['snippet(t)', "snippet(t, '<', '>', '..', -1, 5)", "snippet(t, '<', '>', '..', 0, -3)", "snippet(t, '<', '>', '..', 1, 2)", 'offsets(t)', 'hex(matchinfo(t))', "hex(matchinfo(t, 'pcx'))", "hex(matchinfo(t, 'pcs'))", "hex(matchinfo(t, 'xyb'))", "hex(matchinfo(t, 'na'))", "hex(matchinfo(t, 'l'))", "hex(matchinfo(t, 'ysbx'))"];
for ($i = 0; $i < $n; $i++) {
  $q = $five ? $q5(0) : $q3(0); $f = $five ? $n5 : $n3; $f1 = $f[mt_rand(0, count($f) - 1)]; $f2 = $f[mt_rand(0, count($f) - 1)];
  $c = ['t', 't', 't', 'a', 'b'][mt_rand(0, 4)]; if (!in_array($c, $cols)) $c = 't';
  $tail = $five ? ['', '', ' ORDER BY rank', ' ORDER BY rank, rowid DESC', ' ORDER BY rowid DESC', ' LIMIT 3'][mt_rand(0, 5)] : ['', '', ' ORDER BY rowid DESC', ' ORDER BY rowid', ' LIMIT 3'][mt_rand(0, 4)];
  $sql = "SELECT rowid, $f1, $f2 FROM t WHERE $c MATCH '" . str_replace("'", "''", $q) . "'$tail";
  echo "$sql\n"; $r = @$d->query($sql);
  if (!$r) { echo '  ! ', $d->lastErrorMsg(), "\n"; continue; }
  while ($x = @$r->fetchArray(SQLITE3_NUM)) echo '  ', json_encode(array_map(fn($y) => is_float($y) ? sprintf('%.10e', $y) : (is_string($y) && !preg_match('//u', $y) ? bin2hex($y) : (is_string($y) && strlen($y) > 70 ? preg_replace('/[^ ]*$/', '', substr($y, 0, 50)) . '#' . crc32($y) : $y)), $x), JSON_UNESCAPED_UNICODE), "\n";
  if ($d->lastErrorCode() && $d->lastErrorCode() < 100) echo '  ! ', $d->lastErrorMsg(), "\n"; $r->finalize(); unset($r);
}
}
