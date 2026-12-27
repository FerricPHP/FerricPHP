<?php // The names, tables and types of columns: of a view's expressions, of names in brackets, of pragmas and of the schema.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec("create table user(id integer primary key, name varchar(255), price DECIMAL(10, 2), w double  precision); insert into user values(1, 'ann', 2.5, 1)");
$d->exec("create view v as select id, name as n, upper(name), count(*), price*2, price, w, (name), 'x', 1.5, id+1, price||'', max( name ) from user");
$d->exec('create view nested as select * from (select count(*), max(id)+1 from user)');
$d->exec('create view listed(p, q) as with c as (select upper(name), id from user) select * from c');
$d->exec('create view brackets as select id [the id], 1 [one] from user [u]');
$d->exec('create temp table tt(a)');
$meta = function (string $sql) use ($d) {
    echo $sql, "\n";
    try {
        $s = $d->query($sql);
        for ($i = 0; $i < $s->columnCount(); $i++) {
            $m = $s->getColumnMeta($i);
            echo '  ', $m['name'], ' | ', $m['table'] ?? '-', ' | ', $m['sqlite:decl_type'] ?? '-', "\n";
        }
        echo '  ', show($s->fetchAll(PDO::FETCH_NUM)), "\n";
    } catch (PDOException $e) {
        echo '  ', $e->getMessage(), "\n";
    }
};
array_map($meta, ['select * from v', 'select * from nested', 'select * from listed', 'select * from brackets', 'select "upper(name)", [count(*)] from v', 'pragma table_info(v)', 'pragma table_info(user)', 'pragma database_list', 'pragma user_version',
    "select name, sql from sqlite_master where name = 'brackets'", 'select name from sqlite_temp_master', 'select name from sqlite_schema limit 1', "select name from pragma_table_info('user') limit 1", 'explain query plan select 1',
    'select id [the id], name [nm] from user', 'select id[1] from user', 'select count(*) [n] from user group by [name]', "select case when id=1 then [name] else 'x' end [c d], u.[id] from user [u] where [u].id in ([id], 2)", 'with [q] as (select 1 [z]) select * from [q]', "select 'a' [l], (select 1 [i]) [s], id+1 [t], null [n]", 'select id [a] from user [b] order by [a] desc',
    'select name collate nosuch, (name collate nosuch), name collate nosuch as z from user']);
