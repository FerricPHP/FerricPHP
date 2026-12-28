<?php
// A file with tables WITHOUT ROWID that SQLite made (php8.5):
//   PRAGMA page_size = 512;
//   CREATE TABLE plain(a INTEGER PRIMARY KEY, b UNIQUE);
//   CREATE TABLE names(name TEXT PRIMARY KEY, n INTEGER, note) WITHOUT ROWID;
//   CREATE TABLE notes(note, title TEXT, id INTEGER PRIMARY KEY) WITHOUT ROWID;
//   CREATE TABLE pairs(a TEXT, b INTEGER, c, PRIMARY KEY(b, a)) WITHOUT ROWID;
//   CREATE TABLE codes(id INTEGER PRIMARY KEY, code TEXT UNIQUE, w, UNIQUE(w, code)) WITHOUT ROWID;
//   INSERT INTO plain VALUES(1, 'one');
//   INSERT INTO names VALUES('5', 5, '5'), ('b', 2, 5);
//   INSERT INTO notes VALUES('5', '5', 5), (5, 'five', 6);
//   INSERT INTO pairs VALUES('5', 5, '5'), ('a', 5, 5), ('5', 4, NULL);
//   INSERT INTO codes VALUES(1, 'x', 1), (2, '7', '7');
// Each row that is inserted has to be stored as it is given, or be refused with
// nothing changed: `right` stands for both. After VACUUM each one is stored.
$file = $argv[1] . '/made.db';
copy(__DIR__ . '/made_without_rowid.db', $file);

function rows(SQLite3 $db, string $sql): string
{
    $rows = [];
    for ($all = $db->query($sql); $row = $all->fetchArray(SQLITE3_NUM);) {
        $rows[] = var_export($row, true);
    }
    return preg_replace('/\s+/', ' ', implode(' | ', $rows));
}

function insert(SQLite3 $db, string $table, string $what, array ...$rows): void
{
    $before = rows($db, "SELECT * FROM $table");
    foreach ($rows as $row) {
        try {
            $statement = $db->prepare("INSERT INTO $table $what");
            foreach ($row as $i => $value) {
                $statement->bindValue($i + 1, $value);
            }
            $statement->execute();
            $statement->close();
            $end = 'stored';
        } catch (Exception $e) {
            $end = $e->getMessage();
        }
        $after = rows($db, "SELECT * FROM $table");
        $keys = ['names' => ['name' => 0], 'notes' => ['id' => 2], 'pairs' => ['a' => 0, 'b' => 1]][$table];
        $one = $db->prepare("SELECT * FROM $table WHERE " . implode(' AND ', array_map(fn($k) => "$k = :$k", array_keys($keys))));
        foreach ($keys as $key => $i) {
            $one->bindValue(":$key", $row[$i]);
        }
        $found = $end === 'stored' ? $one->execute()->fetchArray(SQLITE3_NUM) : null;
        $right = $found === $row
            || $after === $before && str_contains($end, "table $table:") && str_contains($end, 'VACUUM');
        echo $table, ' ', json_encode($row), ' ', $right ? 'right' : "WRONG: $end, " . json_encode($found), "\n";
        $before = $after;
    }
}

// Columns come and go, or stay where that can't be done.
foreach (['names DROP COLUMN n' => 'name, note', 'notes DROP COLUMN note' => 'title, id', 'pairs DROP COLUMN c' => 'a, b', 'codes ADD COLUMN z' => 'id, code, w', 'pairs ADD COLUMN z' => 'a, b, c'] as $change => $columns) {
    copy($file, $file . '.2');
    $db = new SQLite3($file . '.2');
    $db->enableExceptions(true);
    $table = strtok($change, ' ');
    $all = "SELECT $columns FROM $table";
    $text = "SELECT sql FROM sqlite_schema WHERE name = '$table'";
    [$rows, $sql] = [rows($db, $all), $db->querySingle($text)];
    try {
        $db->exec("ALTER TABLE $change");
        $end = 'changed';
    } catch (Exception $e) {
        $end = $e->getMessage();
    }
    $changed = $end === 'changed';
    $same = str_replace(', z', '', $db->querySingle($text)) === $sql;
    $right = $rows === rows($db, $all) && $db->querySingle('PRAGMA integrity_check') === 'ok'
        && ($changed ? $same === str_contains($change, 'ADD') : $same && preg_match("/^table $table: no column can be (dropped|added), .*VACUUM/", $end));
    echo $change, ' ', $right ? 'right' : "WRONG: $end, " . $db->querySingle($text), "\n";
    $db->close();
}

$db = new SQLite3($file);
$db->enableExceptions(true);
echo rows($db, 'SELECT * FROM plain'), "\n", rows($db, 'SELECT * FROM codes WHERE code > \'6\' ORDER BY id'), "\n";
$db->exec("INSERT INTO plain VALUES(2, 'two')");
echo rows($db, 'SELECT p.b, c.id FROM plain p JOIN codes c ON c.id = p.a ORDER BY 2'), "\n";

foreach (['before', 'after'] as $vacuum) {
    insert($db, 'names', 'VALUES(?1, ?2, ?3)', ['c', 3, '5'], ['d', 4, 5], ['e', 5, 'x'], ['7', 6, 1.5]);
    insert($db, 'notes', 'VALUES(?1, ?2, ?3)', ['5', 'a', 10], [5, 'b', 11], ['x', '12', 12], [null, 'c', 13], ['007', null, 14]);
    insert($db, 'pairs', 'VALUES(?1, ?2, ?3)', ['x', 7, 'y'], ['8', 8, 8], ['z', 9, null]);
    insert($db, 'notes', "(note, title, id) SELECT ?1, ?2, ?3 WHERE 1", ['9', 'd', 15], ['y', 'e', 16]);
    // Other rows of a statement that is refused aren't stored either.
    $db->exec('CREATE TABLE IF NOT EXISTS log(what)');
    $log = $db->prepare("INSERT INTO log VALUES('3')");
    $log->execute();
    $log->reset();
    $db->exec('CREATE TRIGGER logged AFTER INSERT ON log BEGIN INSERT INTO notes VALUES(new.what, NULL, 20), (new.what || 1, NULL, 21); END');
    try {
        $log->execute();
    } catch (Exception) {
    }
    $log->close();
    $count = $db->querySingle('SELECT (SELECT count(*) FROM log) || (SELECT count(*) FROM notes WHERE id >= 20)');
    $text = $db->querySingle("SELECT count(*) FROM notes WHERE id >= 20 AND typeof(note) = 'text'");
    echo 'by a trigger: ', "$count $text" === '22 2' || $vacuum === 'before' && "$count $text" === '10 0' ? 'right' : "WRONG: $count $text", "\n";
    $db->exec('DROP TRIGGER logged');
    if ($vacuum === 'before') {
        $db->exec('DROP TABLE log');
        $db->exec('VACUUM');
        foreach (['names' => 'name IN (\'c\', \'d\', \'e\', \'7\')', 'notes' => 'id >= 10', 'pairs' => 'b >= 7'] as $table => $new) {
            $db->exec("DELETE FROM $table WHERE $new");
        }
    }
}
// They are ordinary tables now.
$db->exec("UPDATE notes SET note = '6' WHERE id = 5; REPLACE INTO codes VALUES(3, 'x', 3); DELETE FROM pairs WHERE b = 4");
foreach (['plain ORDER BY a', 'names ORDER BY name', 'notes ORDER BY id', 'pairs ORDER BY b, a', 'codes ORDER BY id'] as $table) {
    echo rows($db, "SELECT * FROM $table"), "\n";
}
echo $db->querySingle('PRAGMA integrity_check'), "\n";
