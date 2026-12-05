<?php
$cases = [
  [',', 'a,b,c'], [',', 'abc'], [',', ''], [',', 'a,b,c,'], [',', ',a'], ['::', 'a::b::c'], ['::', 'a:b'],
  ['ab', 'xxabyyabzzab'], [',', ',,,'], ['x', 'x'],
];
$limits = [null, 0, 1, 2, 3, 4, 5, -1, -2, -5, PHP_INT_MAX, PHP_INT_MIN];
for ($round = 0; $round < 3; $round++) {
  foreach ($cases as [$sep, $s]) {
    foreach ($limits as $l) {
      $r = $l === null ? explode($sep, $s) : explode($sep, $s, $l);
      echo json_encode([$sep, $s, $l]), ' => ', json_encode($r), "\n";
    }
  }
}
$a = str_repeat('k', 40); $p = explode(',', $a); $p[0] .= '!'; echo $a, ' ', $p[0], "\n";
