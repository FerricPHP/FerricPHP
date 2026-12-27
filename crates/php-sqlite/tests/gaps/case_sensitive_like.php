<?php // PRAGMA case_sensitive_like changes LIKE.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "select 'a' like 'A'", 'pragma case_sensitive_like = 1', "select 'a' like 'A', 'a' like 'a'", 'pragma case_sensitive_like = 0', "select 'a' like 'A'");
