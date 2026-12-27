<?php // Files with UTF-16 text or an application's collation: whether or not they can be read, looking at them does not change them.
$files = require __DIR__ . '/files.php';
foreach (['utf16', 'collation'] as $kind) {
    $f = "$argv[1]/$kind.db";
    file_put_contents($f, gzuncompress(base64_decode($files[$kind])));
    $old = md5_file($f);
    try { $d = new PDO("sqlite:$f"); $d->query('select a from t')->fetchAll(); } catch (PDOException) { }
    $d = null;
    echo "$kind: ", md5_file($f) === $old ? 'same' : 'changed', ' ', implode(' ', array_map('basename', glob("$f*"))), "\n";
}
