<?php // Default values as PRAGMA table_info gives them.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "create table t(a float default -1.23, b default (0), c default (current_timestamp), d default (1+2), e default null, f default true, g default (json_array()), h default ('x'), i default current_time)", "select name, dflt_value from pragma_table_info('t')");
