<?php // Each database has its own level: that of main says nothing about an attached one.
chdir($argv[1]); $d = new SQLite3('a.db'); $d->exec("ATTACH 'b.db' AS two; ATTACH ':memory:' AS three");
$ask = function (string ...$q) use ($d) { foreach ($q as $s) { $r = @$d->querySingle($s); echo $s, ': ', $r === false ? $d->lastErrorMsg() : var_export($r, true), "\n"; } };
$all = ['PRAGMA synchronous', 'PRAGMA two.synchronous', 'PRAGMA three.synchronous', 'PRAGMA temp.synchronous'];
$ask(...$all); $ask('PRAGMA synchronous=OFF', ...$all); $ask('PRAGMA two.synchronous=EXTRA', ...$all); $ask('PRAGMA "two".synchronous(1)', ...$all); $ask('PRAGMA three.synchronous=0', ...$all);
$ask('BEGIN', 'PRAGMA synchronous=2', 'PRAGMA two.synchronous=2', ...$all); $ask('COMMIT', 'PRAGMA main.synchronous=NORMAL', ...$all); $ask('PRAGMA nix.synchronous', 'PRAGMA nix.synchronous=1');
$ask('DETACH two', "ATTACH 'b.db' AS two", ...$all);
