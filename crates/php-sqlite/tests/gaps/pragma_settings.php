<?php // Pragmas keep the value they are set to.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
foreach (['analysis_limit' => 100, 'cache_size' => 100, 'cache_size ' => -500, 'journal_size_limit' => 1000, 'read_uncommitted' => 1, 'threads' => 2] as $p => $v) { $p = trim($p); ask($d, "pragma $p = $v", "pragma $p"); }
