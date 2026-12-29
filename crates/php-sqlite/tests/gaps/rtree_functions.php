<?php // rtreecheck(), rtreenode(), rtreedepth(), and a damaged tree.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create virtual table r using rtree(id, x0, x1, y0, y1)', 'insert into r values(1, 1.5, 2.25, -3, 1000000), (2, 0.1, 1e10, 123456, 1234567)', 'select rtreenode(2, data) from r_node', 'select rtreenode(1, data) from r_node', 'select rtreenode(9, data) from r_node', "select rtreenode(2, 'text')", "select rtreenode(2, x'00')", 'select rtreedepth(data) from r_node', "select rtreedepth('text')", "select rtreedepth(x'0003')", "select rtreecheck('r')", "select rtreecheck('main', 'r')", "select rtreecheck('none')", "select rtreecheck('sqlite_schema')", 'select rtreecheck()', "select rtreecheck('a', 'b', 'c')",
    'pragma integrity_check', 'pragma quick_check', 'pragma integrity_check(r)');
$d->exec('with recursive n(i) as (values(10) union all select i + 1 from n where i < 200) insert into r select i, i, i + 1, i, i + 1 from n');
ask($d, "select rtreecheck('r')", 'delete from r_rowid where rowid = 20', 'update r_rowid set nodeno = 99 where rowid = 21', 'delete from r_parent where nodeno = 3', "select rtreecheck('r')", 'pragma integrity_check', 'pragma integrity_check(2)', 'pragma quick_check');
ask($d, 'delete from r_node where nodeno = 3', "select rtreecheck('r')", 'select count(*) from r', "update r_node set data = x'0001' where nodeno = 1", "select rtreecheck('r')", 'select count(*) from r', 'insert into r values(1000, 1, 1, 1, 1)');
