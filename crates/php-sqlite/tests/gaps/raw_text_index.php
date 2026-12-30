<?php
// Text that isn't UTF-8 in indexes: the file holds its bytes, in their order.
// So the pages of each index are read here, past the extension.
$dir = $argv[1];

/** The first values of an index's entries, as a walk through its pages finds them. */
function entries(string $file, string $index): array
{
    $db = new SQLite3($file);
    $root = $db->querySingle("SELECT rootpage FROM sqlite_schema WHERE name = '$index'");
    $size = $db->querySingle('PRAGMA page_size');
    $db->close();
    $bytes = file_get_contents($file);
    $varint = function (string $page, int &$at): int {
        for ($n = 0; ; ) {
            $byte = ord($page[$at++]);
            $n = $n << 7 | $byte & 0x7f;
            if ($byte < 0x80) {
                return $n;
            }
        }
    };
    $walk = function (int $number) use (&$walk, $bytes, $size, $varint): array {
        $page = substr($bytes, ($number - 1) * $size, $size);
        $inner = ord($page[0]) === 2;
        $all = [];
        for ($i = 0; $i < unpack('n', $page, 3)[1]; $i++) {
            $at = unpack('n', $page, ($inner ? 12 : 8) + 2 * $i)[1];
            if ($inner) {
                array_push($all, ...$walk(unpack('N', $page, $at)[1]));
                $at += 4;
            }
            $varint($page, $at);
            $start = $at;
            $header = $varint($page, $at);
            $type = $varint($page, $at);
            $all[] = substr($page, $start + $header, $type - 13 >> 1);
        }
        return $inner ? [...$all, ...$walk(unpack('N', $page, 8)[1])] : $all;
    };
    return $walk($root);
}

function show(string $what, string $file): void
{
    foreach (['by_a', 'by_b'] as $index) {
        $all = entries($file, $index);
        $sorted = $all;
        usort($sorted, 'strcmp');
        echo "$what, $index: ", count($all), $sorted === $all ? ' in order ' : ' OUT OF ORDER ', md5(implode("\n", $all)), "\n";
    }
}

function fill(SQLite3 $db, string $schema, int $rows): void
{
    $db->exec("CREATE TABLE $schema.t(id INTEGER PRIMARY KEY, a TEXT, b TEXT)");
    $db->exec("CREATE UNIQUE INDEX $schema.by_a ON t(a)");
    $db->exec("CREATE INDEX $schema.by_b ON t(b, a)");
    $insert = $db->prepare("INSERT INTO $schema.t(a, b) VALUES(?, ?)");
    $names = ["Zo\xeb", "Zo\u{eb}", "Zoe", "\xc4rger", "\u{c4}rger", "\xff\xfe", "\u{ffff}", "\u{1f600}", "a\xe9\xe8", "a\xe9", "\x80", "z"];
    $db->exec('BEGIN');
    for ($i = 0; $i < $rows; $i++) {
        $insert->bindValue(1, $names[$i % 12] . $i * 7919 % 1000 . $names[$i * 5 % 12], SQLITE3_TEXT);
        $insert->bindValue(2, $names[$i * 7 % 12], SQLITE3_TEXT);
        $insert->execute();
        $insert->reset();
    }
    $db->exec('COMMIT');
    $insert->close();
}

foreach (['delete', 'wal'] as $mode) {
    $db = new SQLite3("$dir/$mode.db");
    $db->querySingle("PRAGMA journal_mode = $mode");
    fill($db, 'main', 900);
    $db->exec("UPDATE t SET b = a || x'e9' WHERE id % 7 = 0");
    $db->exec('DELETE FROM t WHERE id % 5 = 1');
    $db->close();
    show($mode, "$dir/$mode.db");
}

$db = new SQLite3("$dir/delete.db");
$db->exec('VACUUM');
$db->exec("VACUUM INTO '$dir/into.db'");
$db->exec("ATTACH '$dir/attached.db' AS other");
fill($db, 'other', 300);
$found = $db->prepare('SELECT count(*) FROM t WHERE a > ? AND a < ?');
$found->bindValue(1, "Zo\xeb");
$found->bindValue(2, "\u{ffff}");
echo $found->execute()->fetchArray()[0], ' of ', $db->querySingle('SELECT count(*) FROM t'), "\n";
$found->close();
echo bin2hex($db->querySingle('SELECT min(a) FROM t')), ' ', bin2hex($db->querySingle('SELECT max(a) FROM t')), "\n";
$rows = $db->query('SELECT DISTINCT b FROM other.t ORDER BY b');
while ($row = $rows->fetchArray(SQLITE3_NUM)) {
    echo bin2hex($row[0]), ' ';
}
$rows->finalize();
echo @$db->exec('INSERT INTO other.t(a) SELECT a FROM other.t LIMIT 1') ? 'twice' : $db->lastErrorMsg(), "\n";
$db->close();
show('vacuum', "$dir/delete.db");
show('into', "$dir/into.db");
show('attached', "$dir/attached.db");

$db = new SQLite3(':memory:');
$db->exec("ATTACH '$dir/of memory.db' AS other");
fill($db, 'other', 300);
fill($db, 'main', 20);
$db->exec("VACUUM INTO '$dir/memory into.db'");
$db->close();
show('of memory', "$dir/of memory.db");
show('memory into', "$dir/memory into.db");
