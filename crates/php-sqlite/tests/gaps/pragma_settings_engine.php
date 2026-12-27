<?php // Pragmas keep the value they are set to, where the engine has to behave otherwise for it.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
foreach (['recursive_triggers' => 1, 'secure_delete' => 'fast', 'schema_version' => 9, 'trusted_schema' => 0] as $p => $v) ask($d, "pragma $p = $v", "pragma $p");
