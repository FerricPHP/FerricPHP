<?php // What CAST(... AS TEXT) makes of bytes that aren't UTF-8 is a text to typeof(), in a query and in a table.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "select typeof(cast(x'fe' as text))", 'create table t(a, b text)', "insert into t values(cast(x'fe' as text), cast(x'61ff' as text))", 'select typeof(a), typeof(b), a, b from t', "update t set a = cast(x'ff' as text)", 'select typeof(a) from t');
