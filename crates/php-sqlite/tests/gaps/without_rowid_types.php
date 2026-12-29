<?php // without_rowid.db, which SQLite wrote, has tables without rowid whose key is not the first column: a value gets the type of its own column.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_types.sqlite';
copy(__DIR__ . '/without_rowid.db', $file);
$d = PDO::connect('sqlite:' . $file);
ask($d, 'select note, typeof(note), id, typeof(id), stars, typeof(stars) from notes order by id',
    "insert into notes values('009', '12', '3'), (9, 13.0, 4), ('x', 14, '2.50')", 'select note, typeof(note), id, typeof(id), stars, typeof(stars) from notes order by id',
    "insert into cells values('007', 'Z', '1', '2'), (8, 'z', 2.0, 2)", "select value, typeof(value), sheet, typeof(col), typeof(line) from cells where sheet = 'z' order by col",
    "insert into prices values('oil', 'c-1', '99')", "insert into prices values('oil', 'c-2', 'much')", "insert into prices values('oil', 5, 5)", 'select label, sku, typeof(sku), cents, typeof(cents) from prices order by sku',
    "insert into sums(code, a) values(12, '34')", 'select code, typeof(code), a, typeof(a), twice, half, typeof(half) from sums order by code',
    "alter table notes add column more text default 5", "insert into notes(id, note) values(15, 1)", 'select id, more, typeof(more) from notes order by id', 'pragma integrity_check');
$s = $d->prepare('insert into notes(note, id) values(?, ?)');
$s->execute(['0020', '20']);
$s->execute([21, 21]);
ask($d, 'select note, typeof(note), id, typeof(id) from notes where id >= 20 order by id');
