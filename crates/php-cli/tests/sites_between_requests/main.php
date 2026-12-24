<?php
$v = (int) ($_GET['v'] ?? 1);
require __DIR__ . '/stable.php';
require __DIR__ . "/roots_$v.php";
require __DIR__ . '/mid.php';
require __DIR__ . '/lib.php';
require __DIR__ . '/changing.php';
echo run_all($v);
