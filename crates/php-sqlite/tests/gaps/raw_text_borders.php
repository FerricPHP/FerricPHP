<?php
// Texts that aren't UTF-8 where a cell goes on in another page: what is in the
// file, read here past the extension, and what a query says of it. The file in
// raw_text_borders.db.gz is SQLite's own.
$dir = $argv[1];
$letters = [
    "\xe9",                       // one byte that is no character
    "\xf3\xb0\xfc",               // the start of a character of four, and another byte
    "\u{F00E9}",                  // a character that an engine may take for a byte
    "\u{F0100}\u{F0080}",         // and one that stands before such a character
    "\xc3\u{e9}\x80",             // a character between bytes that are none
];

/** The texts whose bytes at each of `$at` are `$letter`, a byte of it on the border. */
function text(string $letter, array $at, int $length, string $start): string
{
    $text = str_pad($start, $length, 'abcdefghij klmnop');
    foreach ($at as $i) {
        for ($from = $i; $from < $i + strlen($letter) && $from < $length; $from++) {
            $text[$from] = $letter[$from - $i];
        }
    }
    return $text;
}

/** The payloads of a b-tree's cells in their order, as a walk through its pages finds them. */
function payloads(string $file, string $name): array
{
    $db = new SQLite3($file, SQLITE3_OPEN_READONLY);
    $root = $db->querySingle("SELECT rootpage FROM sqlite_schema WHERE name = '$name'");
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
        $kind = ord($page[0]);
        $inner = $kind < 8;
        $all = [];
        for ($i = 0; $i < unpack('n', $page, 3)[1]; $i++) {
            $at = unpack('n', $page, ($inner ? 12 : 8) + 2 * $i)[1];
            if ($inner) {
                array_push($all, ...$walk(unpack('N', $page, $at)[1]));
                $at += 4;
            }
            if ($kind === 5) {
                continue;
            }
            $length = $varint($page, $at);
            if ($kind === 13) {
                $varint($page, $at);
            }
            $most = $kind === 13 ? $size - 35 : intdiv(($size - 12) * 64, 255) - 23;
            $least = intdiv(($size - 12) * 32, 255) - 23;
            $here = $least + ($length - $least) % ($size - 4);
            $here = $length <= $most ? $length : ($here <= $most ? $here : $least);
            $payload = substr($page, $at, $here);
            for ($next = $here < $length ? unpack('N', $page, $at + $here)[1] : 0; $next; $next = unpack('N', $more)[1]) {
                $more = substr($bytes, ($next - 1) * $size, $size);
                $payload .= substr($more, 4);
            }
            $all[] = substr($payload, 0, $length);
        }
        return $inner ? [...$all, ...$walk(unpack('N', $page, 8)[1])] : $all;
    };
    return $walk($root);
}

function stored(string $what, string $file): void
{
    foreach (['t', 'by_b', 'w', 'by_v'] as $name) {
        $all = payloads($file, $name);
        echo "$what, $name: ", count($all), ' ', md5(implode("\n", $all)), "\n";
    }
}

/** What the database says: values and their lengths, the order, a search, C's own check. */
function said(string $what, SQLite3 $db): void
{
    $of = function (string $sql) use ($db): string {
        $result = $db->query($sql);
        for ($all = []; $result && $row = $result->fetchArray(SQLITE3_NUM); ) {
            $all[] = implode(',', $row);
        }
        return $result ? count($all) . ' ' . md5(implode("\n", $all)) : 'error: ' . $db->lastErrorMsg();
    };
    echo "$what: ", implode("\n    ", [
        $of('SELECT id, b FROM t ORDER BY id'), $of('SELECT id, hex(b), length(b), length(CAST(b AS BLOB)), typeof(b) FROM t ORDER BY id'),
        $of('SELECT id FROM t ORDER BY b, id'), $of('SELECT id FROM t NOT INDEXED ORDER BY +b DESC, id'), $of('SELECT id FROM t ORDER BY b COLLATE NOCASE, id'),
        $of('SELECT k, v FROM w ORDER BY k'), $of('SELECT k FROM w ORDER BY v, k'), $of('SELECT x.id, y.id FROM t x JOIN t y ON x.b < y.b AND y.id < 9 ORDER BY 1, 2'),
        $of('SELECT id, CAST(b AS BLOB) FROM t WHERE id % 3 = 0 ORDER BY id'), $of('SELECT hex(min(b)), hex(max(+b)), count(DISTINCT b) FROM t'),
        $of('PRAGMA integrity_check'), $db->querySingle('PRAGMA integrity_check'),
    ]), "\n";
}

/** Every one of `$texts` is found by its bytes, by the index and without it. */
function found(SQLite3 $db, array $texts): void
{
    $count = [];
    foreach (['SELECT count(*) FROM t WHERE b = ?', 'SELECT count(*) FROM t WHERE +b = ?', 'SELECT count(*) FROM w WHERE k = ?', 'SELECT count(*) FROM w WHERE v >= ?'] as $sql) {
        $statement = $db->prepare($sql);
        foreach ($texts as $text) {
            $statement->bindValue(1, $text, SQLITE3_TEXT);
            $count[$sql] = ($count[$sql] ?? 0) + ($statement->execute()?->fetchArray(SQLITE3_NUM)[0] ?? -1000);
        }
        $statement->close();
    }
    echo 'found: ', implode(' ', $count), "\n";
}

function changed(string $what, SQLite3 $db, string $file, array $texts): void
{
    $count = count($texts);
    $update = $db->prepare('UPDATE t SET b = ? WHERE id = ?');
    $key = $db->prepare('UPDATE w SET k = k || ?, v = ? WHERE k = ?');
    foreach ($texts as $i => $text) {
        // To such a text, from one, and from one to another of another length.
        [$new, $of] = match ($i % 4) { 0 => ["short $i", $i + 1], 1 => [$texts[($i + 7) % $count] . "\xe9$i", $i + 1], 2 => ["\xe8$i", $i + 1], 3 => [str_repeat("$i ", 700), $i + 1] };
        $update->bindValue(1, $new, SQLITE3_TEXT);
        $update->bindValue(2, $of);
        $update->execute();
        if ($i % 5 === 0) {
            foreach ([1 => "\xfe", 2 => $new, 3 => $text] as $n => $value) {
                $key->bindValue($n, $value, SQLITE3_TEXT);
            }
            $key->execute();
        }
    }
    $update->close();
    $key->close();
    said("$what, updated", $db);
    $db->exec("DELETE FROM t WHERE id % 3 = 1; DELETE FROM w WHERE substr(k, 1, 1) = 'x'");
    $delete = $db->prepare('DELETE FROM w WHERE k = ?');
    foreach ($texts as $i => $text) {
        if ($i % 4 === 1) {
            $delete->bindValue(1, $text, SQLITE3_TEXT);
            $delete->execute();
        }
    }
    $delete->close();
    said("$what, deleted", $db);
    echo $db->querySingle('PRAGMA freelist_count') > 0 ? "free pages\n" : "no free page\n";
    $db->exec('VACUUM');
    said("$what, VACUUM", $db);
    $db->close();
    stored("$what, VACUUM", $file);
}

// Lengths around the borders of a table's and an index's cell in a page of 1024 bytes: with
// a header of 3 to 5 bytes, 989 are in a page, or of a longer one 105 to 989 at
// first; an index has 230 or 105 at the most; an overflow page has 1020 more.
$texts = [];
foreach ($letters as $n => $letter) {
    foreach ([[90, 104], [215, 232], [975, 992], [1115, 1127], [2135, 2147]] as [$from, $to]) {
        for ($length = $from; $length <= $to; $length += 1 + $n % 2 * 2) {
            $texts[] = text($letter, [$length - strlen($letter)], $length, "$n $length ");
        }
    }
    foreach ([1300, 2500, 4000] as $length) {
        for ($move = -4; $move <= 1; $move++) {
            // By the border after the local part (of a table and of an index), and after each page.
            $here = 105 + ($length + 5 - 105) % 1020;
            $here = ($here <= 989 ? $here : 105) - 5;
            $at = [$here + $move, $here + 1020 + $move, 100 + $move, 100 + 1020 + $move, $length - 9];
            $texts[] = text($letter, array_filter($at, fn($i) => $i > 12 && $i < $length), $length, "$n $length $move ");
        }
    }
    $texts[] = str_repeat($letter, 1500) . $n;
    $texts[] = str_repeat("$letter ", 60) . $n;
}
shuffle_by($texts);
function shuffle_by(array &$texts): void
{
    usort($texts, fn($a, $b) => crc32($a) <=> crc32($b));
}

function fill(string $file, string $mode, array $texts): SQLite3
{
    $db = new SQLite3($file);
    $db->exec("PRAGMA page_size = 1024; PRAGMA journal_mode = $mode");
    $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, b TEXT); CREATE INDEX by_b ON t(b)');
    $db->exec('CREATE TABLE w(k TEXT PRIMARY KEY, v) WITHOUT ROWID; CREATE INDEX by_v ON w(v)');
    foreach (['INSERT INTO t(b) VALUES(?)', "INSERT INTO w VALUES(?1, substr(?1, 3) || 'v')"] as $sql) {
        $insert = $db->prepare($sql);
        foreach ($texts as $text) {
            $insert->bindValue(1, $text, SQLITE3_TEXT);
            $insert->execute();
        }
        $insert->close();
    }
    return $db;
}

if (isset($argv[2])) { // php8.5 raw_text_borders.php DIR FILE makes SQLite's own.
    fill($argv[2], 'delete', $texts)->close();
    exit;
}
echo count($texts), " texts\n";
foreach (['delete', 'wal'] as $mode) {
    $db = fill("$dir/$mode.db", $mode, $texts);
    said("$mode, written", $db);
    found($db, $texts);
    // Another connection reads the log or the file.
    $other = new SQLite3("$dir/$mode.db");
    said("$mode, beside", $other);
    $other->close();
    $db->close();
    stored("$mode, written", "$dir/$mode.db");
    $db = new SQLite3("$dir/$mode.db");
    changed($mode, $db, "$dir/$mode.db", $texts);
}

$file = "$dir/sqlite.db";
file_put_contents($file, gzdecode(file_get_contents(__DIR__ . '/raw_text_borders.db.gz')));
$before = md5_file($file);
foreach ([SQLITE3_OPEN_READONLY, SQLITE3_OPEN_READWRITE] as $flags) {
    $db = new SQLite3($file, $flags);
    said("SQLite's", $db);
    found($db, $texts);
    $db->close();
    echo md5_file($file) === $before ? "as it was\n" : "ANOTHER FILE\n";
}
stored("SQLite's", $file);
changed("SQLite's", new SQLite3($file), $file, $texts);

// Pages that SQLite filled to the end with short texts, one byte of each no character.
$db = new SQLite3("$dir/short.db");
$db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, b TEXT); CREATE INDEX by_b ON t(b); BEGIN');
for ($i = 0; $i < 600; $i++) {
    $db->exec(sprintf("INSERT INTO t(b) VALUES('%04d Q %s')", $i * 7919 % 600, str_repeat('b', 50)));
}
$db->exec('COMMIT; VACUUM');
$db->close();
file_put_contents("$dir/short.db", str_replace(' Q ', " \xe9 ", file_get_contents("$dir/short.db")));
$before = md5_file("$dir/short.db");
$db = new SQLite3("$dir/short.db");
foreach (['SELECT count(*), sum(length(b)), hex(max(b)) FROM t', "SELECT id FROM t WHERE b >= '0300 \xe9' ORDER BY b LIMIT 1", 'PRAGMA integrity_check'] as $sql) {
    echo implode(' ', $db->querySingle($sql, true) ?: [$db->lastErrorMsg()]), "\n";
}
echo md5_file("$dir/short.db") === $before ? "as it was\n" : "ANOTHER FILE\n";
$db->exec("UPDATE t SET b = b || '\xe9' WHERE id % 3 = 0; DELETE FROM t WHERE id % 7 = 0");
echo implode(' ', $db->querySingle('SELECT count(*), sum(length(b)), hex(max(b)) FROM t', true)), ' ', $db->querySingle('PRAGMA integrity_check'), "\n";
