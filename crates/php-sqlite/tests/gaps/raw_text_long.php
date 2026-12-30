<?php
// Text that isn't UTF-8 in rows too long for a page, as caches, sessions and
// queues bind it: PHP gets the bytes back, and finds the row by them.
$dir = $argv[1];

function noise(int $length, int $seed): string
{
    for ($all = "\xe9$seed\xff"; strlen($all) < $length; ) {
        $all .= hash('sha256', "$seed." . strlen($all), true);
    }
    return substr($all, 0, $length);
}

function rows(string $what, PDO $db, string $table = 'cache'): void
{
    echo "$what:";
    foreach ($db->query("SELECT id, name, body, note, hits FROM $table ORDER BY id")->fetchAll(PDO::FETCH_NUM) as [$id, $name, $body, $note, $hits]) {
        echo " $id=", bin2hex($name), '/', strlen($body), ':', md5($body), '/', bin2hex($note ?? ''), "/$hits";
    }
    echo "\n";
}

$bodies = [
    noise(20, 1), noise(3000, 2), noise(4080, 3), noise(9000, 4), noise(100000, 5),
    str_repeat('a', 9000) . "\xe9", str_repeat('é', 5000), str_repeat("caf\xe9 ", 1200), gzcompress(str_repeat('abc', 50000)),
];
foreach (['delete', 'wal'] as $mode) {
    $file = "$dir/long-$mode.db";
    $db = new PDO("sqlite:$file");
    $db->query("PRAGMA journal_mode = $mode")->fetchAll();
    $db->exec('CREATE TABLE cache(id INTEGER PRIMARY KEY, name TEXT UNIQUE, body TEXT, note, hits INT)');
    $db->exec('CREATE INDEX by_hits ON cache(hits, name)');
    $db->exec('CREATE TABLE seen(id INTEGER PRIMARY KEY, name TEXT, body BLOB, note, hits INT)');
    $db->exec('CREATE TRIGGER t AFTER UPDATE OF hits ON cache BEGIN INSERT INTO seen(name, body, note, hits) VALUES(new.name, new.body, new.note, old.hits); END');
    $insert = $db->prepare('INSERT INTO cache(name, body, note, hits) VALUES(?, ?, ?, ?)');
    foreach ($bodies as $i => $body) {
        $insert->execute(["Zo\xeb$i", $body, $i % 2 ? "\xfc" : null, $i]);
    }
    rows("$mode, written", $db);

    $find = $db->prepare('SELECT id FROM cache WHERE body = ?');
    $other = $db->prepare('SELECT count(*) FROM cache WHERE body <> ?');
    $in = $db->prepare('SELECT count(*) FROM cache WHERE body IN (?, ?)');
    foreach ($bodies as $i => $body) {
        $find->execute([$body]);
        $other->execute([$body]);
        $in->execute([$body, $bodies[0]]);
        echo implode(',', $find->fetchAll(PDO::FETCH_COLUMN)), ' ', $other->fetchColumn(), ' ', $in->fetchColumn(), "\n";
    }
    $find->execute([noise(9000, 6)]);
    var_dump($find->fetchColumn());

    $db->exec('UPDATE cache SET hits = hits + 1 WHERE id % 2 = 0');
    $db->prepare('UPDATE cache SET note = ? WHERE body = ?')->execute(["\xe4\xf6", $bodies[4]]);
    $put = $db->prepare('INSERT INTO cache(name, body, hits) VALUES(?, ?, 0) ON CONFLICT(name) DO UPDATE SET body = excluded.body, hits = hits + 1');
    $put->execute(["Zo\xeb0", $bodies[3]]);
    $put->execute(["new \xeb", $bodies[4]]);
    $db->prepare('REPLACE INTO cache(name, body, hits) VALUES(?, ?, 7)')->execute(["Zo\xeb1", $bodies[7]]);
    $db->exec('INSERT INTO seen(name, body, note, hits) SELECT name, body, note, -1 FROM cache WHERE id > 5');
    rows('changed', $db);
    rows('copied', $db, 'seen');

    $db->beginTransaction();
    $db->prepare('UPDATE cache SET body = ?')->execute([noise(7000, 8)]);
    $db->rollBack();
    $delete = $db->prepare('DELETE FROM cache WHERE body = ?');
    $delete->execute([$bodies[8]]);
    echo $delete->rowCount(), "\n";
    $db->exec('CREATE INDEX by_name ON cache(name, note)');
    $db->exec('REINDEX');
    unset($insert, $find, $other, $in, $put, $delete);
    $db->exec('VACUUM');
    $db = null;

    $db = new PDO("sqlite:$file");
    rows('again', $db);
    echo implode(' ', array_map('bin2hex', $db->query('SELECT name FROM cache INDEXED BY by_name ORDER BY name')->fetchAll(PDO::FETCH_COLUMN))), "\n";
    echo implode(' ', $db->query('SELECT hex(substr(CAST(body AS BLOB), 1, 6)) || length(CAST(body AS BLOB)) FROM cache ORDER BY id')->fetchAll(PDO::FETCH_COLUMN)), "\n";
    echo $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
    $db = null;
}

// The same by SQLite3, which ends a text at a NUL.
$bodies = str_replace("\0", 'z', $bodies);
$db = new SQLite3("$dir/long3.db");
$db->exec('CREATE TABLE t(a, b)');
$insert = $db->prepare('INSERT INTO t VALUES(:a, :b)');
foreach ($bodies as $i => $body) {
    $insert->bindValue(':a', $body, $i % 3 ? SQLITE3_TEXT : SQLITE3_BLOB);
    $insert->bindValue(':b', "\xe9$i");
    $insert->execute();
    $insert->reset();
}
$insert->close();
$rows = $db->query('SELECT a, b FROM t ORDER BY rowid');
for ($i = 0; $row = $rows->fetchArray(SQLITE3_NUM); $i++) {
    echo $row[0] === $bodies[$i] && $row[1] === "\xe9$i" ? 'same ' : 'OTHER ';
}
$rows->finalize();
$db->close();
echo "\n";
