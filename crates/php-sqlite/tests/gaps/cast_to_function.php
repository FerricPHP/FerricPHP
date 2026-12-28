<?php // CAST(... AS TEXT) keeps bytes that aren't UTF-8 where they go to PHP, to hex() or into a table.
require __DIR__ . '/ask.php';
$d = PDO::connect('sqlite::memory:');
$d->createFunction('bytes', fn(...$a) => implode(',', array_map(fn($v) => gettype($v) . ':' . bin2hex((string) $v), $a)));
$d->createFunction('regexp', fn($p, $s) => preg_match("\x01$p\x01", $s), 2);
$d->createAggregate('joined', fn($c, $n, $a) => $c . bin2hex($a), fn($c) => $c);
ask($d, 'create table b(id integer primary key, v blob, n)', "insert into b(v, n) values(x'61ff62', 1), (x'c3a9', 2.5), (x'00ff', null), ('é', 'x'), (12, x'39')",
    // To functions of the application and hex().
    'select bytes(cast(v as text), cast(n as text)) from b', 'select hex(cast(v as text)), hex(cast(n as char(5))) from b',
    'select joined(cast(v as text)) from b', "select cast(v as text) not regexp 'a.b' from b", "select id from b where cast(v as text) regexp '\\xff'", "select regexp('^a\\xFFb$', cast(v as text)) from b", "select cast(v as text) regexp 'a.b' from b",
    "select hex((cast(x'e9' as text))), hex(coalesce(null, cast(x'e9' as text))), hex(ifnull(cast(x'e9' as varchar), 1)), hex(cast(x'e9' as text) collate nocase)",
    "select hex(case when 1 then cast(x'e9' as text) else 'a' end), hex(cast(cast(x'e9' as text) as blob))", 'select id from b where bytes(cast(v as text)) = \'string:61ff62\'',
    // As a value of the result.
    "select cast(v as text) from b", "select cast(v as text) as t from b where id = 1", 'select cast(n as text), cast(n as clob) from b', "select distinct cast(v as text) from b where v < x'62'",
    // An alias is the expression it names, with the affinity of the cast.
    'select cast(id as text) as t from b where t = 5', 'select cast(id as text) as t from b where 5 = t', 'select cast(id as text) as t from b group by id having t = 5', 'select id from b where cast(id as text) = 5',
    'select t = 5 from (select cast(id as text) as t from b) where t > 4', 'select cast(id as text) t from b where exists (select 1 where t = 5)',
    // Characters are counted as before.
    "select length(cast(x'c3a9ff' as text)), hex(substr(cast(x'c3a9ff' as text), 1, 1)), typeof(cast(x'c3a9' as text)), typeof(cast(12 as text))");
echo "-- stored\n";
ask($d, 'create table s(a text, b, c integer, d varchar(9))', "insert into s values(cast(x'ff61' as text), cast('é' as text), cast('12' as text), cast(1.50 as text))", 'insert into s(a, b) select cast(v as text), cast(id as text) from b order by id',
    "update s set d = cast(x'fe' as text) where a = 'é'", 'select a, b, c, d, typeof(b), typeof(c) from s where rowid <> 5', "insert into s(a) values(cast(x'fd' as text)) returning hex(a)",
    "create table made as select cast(id as text) as t, cast(v as text) as v from b where id = 4", 'select sql from sqlite_schema where name = \'made\'', 'select t, v from made where t = 4');
echo "-- names\n";
foreach (["select cast(v as text) from b", 'select CAST( v  AS TEXT ), hex(cast(v as text)), bytes( cast(v as text) ) from b', 'select cast(v as text) "x y", (cast(v as text)) from b'] as $sql) {
    $s = $d->query($sql);
    for ($i = 0; $i < $s->columnCount(); $i++) {
        echo $s->getColumnMeta($i)['name'], "\n";
    }
}
echo "-- indexes on expressions\n";
ask($d, 'create table i(a)', 'create unique index i1 on i(hex(cast(a as text)))', "insert into i values('a')", "insert into i values('a') on conflict(hex(cast(a as text))) do update set a = 'b'", 'select a from i where hex(cast(a as text)) = \'62\'',
    'create view w as select cast(v as text) as v, hex(cast(id as text)) as h from b', 'select h from w', "create trigger tr after insert on i begin insert into s(a, b) values('from', cast(new.a as text)); end", "insert into i values(x'6263')", "select b, typeof(b) from s where a = 'from'");
$s = $d->prepare('select cast(? as text), hex(cast(? as text))');
$s->execute(["caf\xe9", "caf\xe9"]);
echo show($s->fetch(PDO::FETCH_NUM)), "\n";
