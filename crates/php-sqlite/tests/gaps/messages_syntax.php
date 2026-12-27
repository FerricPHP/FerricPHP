<?php // Error messages for text that is no SQL.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "select 'abc", 'select "abc', 'select #', 'select 123abc', 'select 1__0', 'create tabl t(a)');
