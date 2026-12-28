<?php
// Text that isn't UTF-8 (Latin-1 here) on several pages that are written at
// once: what the file holds, and what is read after it was opened again.
$file = $argv[1] . '/raw.db';

function open(string $file): PDO {
    return new PDO("sqlite:$file");
}

/** `$rows` texts beside one another, four on a page. */
function fill(PDO $db, string $table, int $rows, string $end = ''): void {
    $insert = $db->prepare("INSERT INTO $table VALUES(?, CAST(? AS TEXT))");
    for ($i = 0; $i < $rows; $i++) {
        $insert->bindValue(1, $i, PDO::PARAM_INT);
        $insert->bindValue(2, "Z\xfcrich \xe4" . str_repeat('x', 900) . $end, PDO::PARAM_LOB);
        $insert->execute();
    }
}

function show(string $what, string $file, string $table = 't'): void {
    $bytes = file_get_contents($file);
    $db = open($file);
    $read = $db->query("SELECT count(*), count(DISTINCT s), hex(substr(CAST(min(s) AS BLOB), 1, 9)), min(typeof(s)) FROM $table")
        ->fetch(PDO::FETCH_NUM);
    echo $what, ': ', substr_count($bytes, "Z\xfcrich \xe4x"), ' in the file, read ', implode(' ', $read), ', ',
        $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
}

foreach (['delete', 'truncate', 'persist', 'memory', 'off', 'wal'] as $mode) {
    foreach ([1, 4, 9, 40] as $rows) {
        foreach (glob("$file*") as $old) {
            unlink($old);
        }
        $db = open($file);
        $db->exec("PRAGMA journal_mode=$mode");
        $db->exec('CREATE TABLE t(n INTEGER, s TEXT)');
        $db->beginTransaction();
        fill($db, 't', $rows);
        $db->commit();
        $db = null;
        show("$mode, $rows rows at once", $file);
    }

    $db = open($file);
    $db->exec('UPDATE t SET n = n + 1');
    $db = null;
    show("$mode, all changed", $file);

    $db = open($file);
    $db->exec('CREATE TABLE copy AS SELECT * FROM t');
    $db->exec('DELETE FROM t WHERE n % 3 = 0');
    $db = null;
    show("$mode, a third deleted, and copied before", $file);
    show("$mode, the copy", $file, 'copy');

    $db = open($file);
    $db->exec('DROP TABLE copy');
    $db->exec('VACUUM');
    $db = null;
    show("$mode, VACUUM", $file);

    $db = open($file);
    @unlink("$file.into");
    $db->exec("VACUUM INTO '$file.into'");
    $db->exec("ATTACH '$file.other' AS other");
    $db->exec('CREATE TABLE other.t(n INTEGER, s TEXT)');
    $db->beginTransaction();
    fill($db, 'other.t', 30);
    $db->commit();
    $db = null;
    show("$mode, VACUUM INTO", "$file.into");
    show("$mode, an attached file", "$file.other");
}

/** An empty database with pages of `$size` bytes, `$reserved` of them left alone. */
function blank(string $file, int $size, int $reserved): void {
    foreach (glob("$file*") as $old) {
        unlink($old);
    }
    $db = open($file);
    $db->exec("PRAGMA page_size=$size");
    $db->exec('CREATE TABLE t(n)');
    $db->exec('DROP TABLE t');
    $db->exec('VACUUM');
    $db = null;
    $page = file_get_contents($file);
    $page[20] = chr($reserved);
    file_put_contents($file, substr_replace($page, pack('n', ($size - $reserved) & 0xffff), 105, 2));
}

/** The texts of `$table`: how many, how many different ones, and two of them. */
function texts(PDO $db, string $table): string {
    $row = $db->query("SELECT count(*), count(DISTINCT s), min(s), max(s) FROM $table")->fetch(PDO::FETCH_NUM);
    return implode(' ', [$row[0], $row[1], bin2hex(substr($row[2], 0, 9)), bin2hex(substr($row[3], 0, 9))]);
}

/** Runs a case; one that can't go on says why. */
function attempt(callable $case): void {
    try {
        $case();
    } catch (PDOException $e) {
        echo '  ', $e->getMessage(), "\n";
    }
}

// A file that has such text already, attached to a file and to a database in
// memory: read, written to, and read by itself again.
foreach ([$file, ':memory:'] as $main) {
    $name = $main === $file ? 'a file' : 'memory';
    foreach ([[4096, 0], [512, 0], [1024, 0], [65536, 0], [4096, 32], [1024, 255]] as [$size, $reserved]) {
        attempt(function () use ($file, $main, $name, $size, $reserved) {
            $what = "attached to $name, pages of $size - $reserved";
            blank($file, $size, $reserved);
            blank("$file.other", $size, $reserved);
            $db = open("$file.other");
            $db->exec('CREATE TABLE t(n INTEGER PRIMARY KEY, s TEXT)');
            $db->exec('CREATE TABLE u(n INTEGER, s TEXT)');
            $insert = $db->prepare('INSERT INTO t VALUES(?, ?)');
            foreach (range(1, 60) as $n) {
                $insert->execute([$n, "Z\xfcrich \xe4" . str_repeat('x', 180) . $n]);
            }
            $db = $insert = null;
            show("$what, before", "$file.other");

            $db = open($main);
            $db->exec("PRAGMA page_size=$size");
            $db->exec("ATTACH '$file.other' AS other");
            echo "  read: ", texts($db, 'other.t'), "\n";
            $db->prepare('UPDATE other.t SET s = ? WHERE n = ?')->execute(["K\xf6ln", 3]);
            $db->exec('INSERT INTO other.u SELECT * FROM other.t');
            $db->exec('CREATE TABLE here AS SELECT * FROM other.t');
            echo "  written: ", texts($db, 'other.t'), ', ', texts($db, 'other.u'), ', ', texts($db, 'here'), "\n";
            $db->exec('DROP TABLE here');
            $db = null;
            show('  t', "$file.other");
            show('  u', "$file.other", 'u');
            $bytes = file_get_contents("$file.other");
            $left = array_filter(str_split($bytes, $size), fn($page) => $reserved && trim(substr($page, -$reserved), "\0") !== '');
            echo '  pages ', strlen($bytes) % $size, ' ', ord($bytes[20]), ' ', count($left), "\n";

            $db = open("$file.other");
            $db->exec('VACUUM');
            @unlink("$file.into");
            $db->prepare('VACUUM INTO ?')->execute(["$file.into"]);
            $db = null;
            show('  VACUUM', "$file.other", 'u');
            show('  VACUUM INTO', "$file.into", 'u');
        });
    }
}

// What a database in memory is written to.
$db = open(':memory:');
$db->exec('CREATE TABLE t(n INTEGER, s TEXT)');
fill($db, 't', 40);
foreach (['exec', 'prepare'] as $how) {
    @unlink("$file.into");
    $done = $db->$how("VACUUM INTO '$file.into'");
    $how === 'prepare' && $done->execute();
    show("VACUUM INTO from memory, $how", "$file.into");
}
$db = null;

// `VACUUM` gives the file pages of another size.
foreach ([1024, 8192, 65536] as $size) {
    blank($file, 4096, 0);
    $db = open($file);
    $db->exec('CREATE TABLE t(n INTEGER, s TEXT)');
    fill($db, 't', 40);
    $db->exec("PRAGMA page_size=$size");
    $db->exec('VACUUM');
    $db = null;
    show('pages of ' . unpack('n', file_get_contents($file), 16)[1], $file);
}

// The pages of an index, those above its leaves too.
foreach (['main', 'other'] as $schema) {
    attempt(function () use ($file, $schema) {
        blank($file, 4096, 0);
        blank("$file.other", 4096, 0);
        $db = open($file);
        $db->exec("ATTACH '$file.other' AS other");
        $db->exec("CREATE TABLE $schema.t(n INTEGER, s TEXT)");
        $db->exec("CREATE INDEX $schema.i ON t(s)");
        $db->beginTransaction();
        foreach (range(1, 60) as $n) {
            $db->prepare("INSERT INTO $schema.t VALUES(?, ?)")->execute([$n, "Z\xfcrich \xe4x" . str_repeat($n % 10, 700) . $n]);
        }
        $db->commit();
        $db = null;
        $name = $schema === 'main' ? $file : "$file.other";
        show("an index in $schema", $name);
        $db = open($name);
        $find = $db->prepare('SELECT n FROM t WHERE s = ?');
        $found = 0;
        foreach (range(1, 60) as $n) {
            $find->execute(["Z\xfcrich \xe4x" . str_repeat($n % 10, 700) . $n]);
            $found += $find->fetchColumn() === $n;
        }
        echo "  found $found\n";
        $db = $find = null;
    });
}
