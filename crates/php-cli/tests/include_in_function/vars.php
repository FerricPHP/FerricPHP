<?php
// Leaves two variables in the scope that includes it.
$fromFile = isset($fromFile) ? $fromFile + 1 : 1;
$other = 'o' . (isset($n) ? $n : '?');
return 'vars';
