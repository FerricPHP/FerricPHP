<?php
// An element that is a reference nobody else holds: a function that keeps it
// a reference shares it between its argument and its result, and a write to a
// copy of the result shows in both; one that takes the value does not.
function t(string $n, callable $f) {
  foreach (['list' => [1, 2, 3], 'holes' => [1 => 1, 3 => 2], 'hash' => ['q' => 1, 2, 3]] as $k => $a) {
    $r = &$a[array_key_first($a)]; unset($r);
    $b = $f($a); $c = $b;
    foreach ($c as $i => $_) $c[$i] = 'w';
    echo "$n $k ", json_encode($a), ' ', json_encode($b), "\n";
  }
}
t('pad', fn($a) => array_pad($a, 5, 0));
t('pad-', fn($a) => array_pad($a, -5, 0));
t('shuffle', function ($a) { mt_srand(3); shuffle($a); return $a; });
t('Randomizer', fn($a) => (new Random\Randomizer(new Random\Engine\Mt19937(3)))->shuffleArray($a));
foreach (['array_values', 'array_reverse', 'array_merge', 'array_unique', 'array_filter', 'array_flip', 'iterator_to_array'] as $f) t($f, fn($a) => $f($f === 'iterator_to_array' ? new ArrayIterator($a) : $a));
t('slice', fn($a) => array_slice($a, 0, 2));
t('slicek', fn($a) => array_slice($a, 0, 2, true));
t('splice', function ($a) { array_splice($a, 1, 1, ['n', 'm']); return $a; });
t('splice-removed', function ($a) { return array_splice($a, 0, 2); });
t('replace', fn($a) => array_replace($a, [9 => 9]));
t('replace2', fn($a) => array_replace([9 => 9], $a));
t('merge2', fn($a) => array_merge([0], $a, [1]));
t('merge0', fn($a) => array_merge($a, []));
t('mergerec', fn($a) => array_merge_recursive($a, ['z' => 1]));
t('plus', fn($a) => $a + [9 => 9]);
t('plus2', fn($a) => [9 => 9] + $a);
t('chunk', fn($a) => array_chunk($a, 2)[0]);
t('chunkk', fn($a) => array_chunk($a, 2, true)[0]);
t('spread', fn($a) => [...$a, 5]);
t('spread0', fn($a) => [...$a]);
t('sort', function ($a) { sort($a); return $a; });
t('rsort', function ($a) { rsort($a); return $a; });
t('usort', function ($a) { usort($a, fn($x, $y) => $y <=> $x); return $a; });
t('ksort', function ($a) { ksort($a); return $a; });
t('asort', function ($a) { asort($a); return $a; });
t('multisort', function ($a) { array_multisort($a); return $a; });
t('shift', function ($a) { array_shift($a); return $a; });
t('unshift', function ($a) { array_unshift($a, 0); return $a; });
t('push', function ($a) { array_push($a, 0); return $a; });
t('pop', function ($a) { array_pop($a); return $a; });
t('ikey', fn($a) => array_intersect_key($a, $a));
t('intersect', fn($a) => array_intersect($a, $a));
t('iassoc', fn($a) => array_intersect_assoc($a, $a));
t('diff', fn($a) => array_diff($a, [9]));
t('diffkey', fn($a) => array_diff_key($a, [9 => 1]));
t('diffassoc', fn($a) => array_diff_assoc($a, [9 => 1]));
t('diff0', fn($a) => array_diff($a, []));
t('diff01', fn($a) => array_diff($a));
t('column', fn($a) => array_column([$a, $a], array_key_first($a)));
t('combine', fn($a) => array_combine($a, $a));
t('combine2', fn($a) => array_combine(array_keys($a), $a));
t('fill', fn($a) => array_fill(0, 2, $a)[0]);
t('changecase', fn($a) => array_change_key_case($a, CASE_UPPER));
t('map0', fn($a) => array_map(null, $a));
t('map2', fn($a) => array_map(null, $a, $a)[0]);
t('mapk', fn($a) => array_map(fn($v) => $v, $a));
t('filter', fn($a) => array_filter($a, fn($v) => true));
t('ao', fn($a) => (new ArrayObject($a))->getArrayCopy());
t('obj', fn($a) => (array) (object) $a);
t('fixed', fn($a) => SplFixedArray::fromArray($a, false)->toArray());
t('compact', fn($a) => compact('a')['a']);
t('variadic', fn($a) => (fn(...$z) => $z)(...array_values($a)));
t('fga', fn($a) => (function () { return func_get_args(); })(...array_values($a)));
t('end', fn($a) => [end($a), 1]);
t('min', fn($a) => [min($a), 1]);
t('rand', fn($a) => [$a[array_rand($a)]]);
t('replacerec', fn($a) => array_replace_recursive($a, [9 => 9]));
t('unser', fn($a) => unserialize(serialize($a)));
t('uintersect', fn($a) => array_uintersect($a, $a, fn($x, $y) => $x <=> $y));
t('udiff', fn($a) => array_udiff($a, [7], fn($x, $y) => $x <=> $y));
t('ukey', fn($a) => array_intersect_ukey($a, $a, fn($x, $y) => $x <=> $y));
t('dukey', fn($a) => array_diff_ukey($a, [77 => 1], fn($x, $y) => $x <=> $y));
t('uniqreg', fn($a) => array_unique($a, SORT_REGULAR));
t('dll', function ($a) { $q = new SplQueue; foreach ($a as &$v) $q[] = $v; return iterator_to_array($q); });
// shuffle() in place, with iterators
foreach ([[1, 2, 3, 4], [1 => 1, 3 => 2, 5 => 3], ['q' => 1, 2, 3, 4]] as $a) {
  $r = &$a[array_key_first($a)]; unset($r); mt_srand(5); shuffle($a); $c = $a; foreach ($c as $i => $_) $c[$i] = 'w'; echo json_encode($a), "\n";
}
foreach ([[1, 2, 3, 4], [1 => 1, 3 => 2, 5 => 3, 9 => 4, 11 => 5], ['q' => 1, 2, 3, 4, 'z' => 5]] as $a)
  for ($s = 0; $s < 6; $s++) { $x = $a; mt_srand($s); $n = 0; foreach ($x as $k => &$v) { echo $k, ':', $v, ' '; if ($n++ == 1) shuffle($x); if ($n > 12) break; } unset($v); echo json_encode($x), "\n"; }
