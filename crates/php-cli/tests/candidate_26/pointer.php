<?php
// The internal pointer after a copy, and after a sort of nothing or one element.
foreach ([[rand(1,1),2], ['a'=>rand(1,1),'b'=>2], ['a'=>[rand()], 'b'=>2]] as $a) {
 end($a); next($a); $b=$a; $b[]=3; var_dump(key($b), key($a));
 $c=$a; unset($c['zz']); var_dump(key($c));
 $d=$a; foreach ($d as &$v) {} unset($v); var_dump(key($d));
 $e = $a + $a; var_dump(key($e)); $e = $a + [9=>1]; var_dump(key($e));
 $o=(object)$a; var_dump(key($a));
 $f=$a; $f += ['n' => 1]; var_dump(key($f), key($a));
 $a += ['n' => 1]; var_dump(key($a)); $a += $a; var_dump(key($a));
}
$a=['a'=>rand(1,1),'b'=>2,'c'=>3]; unset($a['a']); end($a); next($a); $b=$a; $b[]=3; var_dump(key($b));
$a=['a'=>rand(1,1),'b'=>2,'c'=>3]; unset($a['c']); end($a); $b=$a; $b[]=3; var_dump(key($b)); next($a); $b=$a; $b[]=3; var_dump(key($b));
$mk = [
 'one' => function () { return [rand(1,1)]; },
 'hash1' => function () { return ['k' . rand(1,1) => 5]; },
 'holed' => function () { $a = [rand(1,1), 2, 3]; unset($a[0], $a[1]); return $a; },
 'holedh' => function () { $a = ['a'=>rand(1,1), 'b'=>2, 'c'=>3]; unset($a['a'], $a['b']); return $a; },
 'empty' => function () { $a = [rand(1,1)]; unset($a[0]); return $a; },
 'two' => function () { return [rand(1,1),2]; },
];
$sorts = [];
foreach (['sort','rsort','asort','arsort','ksort','krsort','natsort','natcasesort'] as $f) $sorts[$f] = fn(&$a) => $f($a);
foreach (['usort','uasort','uksort'] as $f) $sorts[$f] = fn(&$a) => $f($a, fn($x, $y) => 0);
foreach ($sorts as $f => $sort)
 foreach ($mk as $n => $m) {
  // (php-src after 8.5 makes a hash of a list ksort() is given.)
  if (($f === 'ksort' || $f === 'krsort') && in_array($n, ['one', 'holed', 'empty', 'two'])) continue;
  $a = $m(); end($a); next($a);
  $sort($a);
  echo "$f $n: "; var_dump(key($a)); mt_srand(3); echo $a ? json_encode(array_rand($a)) : '-', ' ';
  ob_start(); debug_zval_dump($a); echo strtok(ob_get_clean(), "\n"), ' '; $a[] = 1; echo array_key_last($a), "\n";
 }
$a = [rand(1, 1), 2, 3];
sort($a); asort($a); echo json_encode($a), key($a), "\n";
// Past the end of a list with holes that becomes a hash: beyond the hash's end.
$a = [rand(1, 1), 2, 3]; unset($a[0]); end($a); next($a); $a['k'] = 1; var_dump(key($a)); $a['l'] = 1; var_dump(key($a));
$a = ['a' => rand(1, 1), 'b' => 2, 'c' => 3, 'd' => 4]; unset($a['a'], $a['d']); $b = $a; $b['x'] = 1; var_dump(key($b));
end($a); $b = $a; $b['x'] = 1; var_dump(key($b)); next($a); $b = $a; $b['x'] = 1; var_dump(key($b));
// An array walked where it is keeps its pointer; a shared one is copied.
$a = [rand(1, 1), 2]; end($a); next($a); array_walk($a, function (&$v) { $v++; }); var_dump(key($a));
$b = $a; array_walk_recursive($a, function (&$v) { $v++; }); var_dump(key($a), key($b)); echo json_encode([$a, $b]), "\n";
