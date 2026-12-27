<?php // What the application asks about the library.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "select sqlite_compileoption_used('THREADSAFE')", "select count(*) from pragma_compile_options where compile_options like 'THREADSAFE=%'", 'select sqlite_compileoption_get(0) is not null', "select name from pragma_pragma_list where name = 'user_version'", "select name from pragma_module_list where name = 'json_each'");
