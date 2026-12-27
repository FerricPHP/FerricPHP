<?php // A request that only reads leaves the file as it is, and nothing beside it.
$files = require __DIR__ . '/files.php';
foreach (['plain', 'full', 'fts5'] as $kind) {
    $f = "$argv[1]/$kind.db";
    file_put_contents($f, gzuncompress(base64_decode($files[$kind])));
    touch($f, 1000000);
    $old = md5_file($f);
    foreach (['PDO', 'SQLite3'] as $class) {
        $d = $class === 'PDO' ? new PDO("sqlite:$f") : new SQLite3($f);
        $r = $d->query('select count(*) from t');
        echo "$kind $class: ", $class === 'PDO' ? $r->fetchColumn() : $r->fetchArray(SQLITE3_NUM)[0], ' ';
        echo implode(' ', array_map('basename', glob("$f*"))), ' ';
        $r = $d = null;
        clearstatcache();
        echo md5_file($f) === $old && filemtime($f) === 1000000 ? 'untouched' : 'written to', "\n";
    }
}
