<?php
// SQLite finds the module of a virtual table in any case. The file was made by
// php8.5:
//   PRAGMA page_size = 512;
//   CREATE VIRTUAL TABLE three USING FTS3(a, b);
//   CREATE VIRTUAL TABLE four USING Fts4(a, tokenize=porter);
//   CREATE VIRTUAL TABLE five USING FTS5(a, b);
//   CREATE VIRTUAL TABLE words USING Fts5Vocab(five, row);
//   CREATE VIRTUAL TABLE r USING RTREE(id, x0, x1);
//   CREATE VIRTUAL TABLE i USING Rtree_I32(id, x0, x1);
//   CREATE VIRTUAL TABLE small USING rtree(id, x0, x1);
// with two rows in each but `words`. What a write to them does is in
// fts_of_sqlite.php.
$file = $argv[1] . '/capitals.db';
copy(__DIR__ . '/module_in_capitals.db', $file);

function ask(PDO $db, string ...$all): void
{
    foreach ($all as $sql) {
        echo str_replace("{$GLOBALS['argv'][1]}/", '', $sql), "\n";
        try {
            $rows = $db->query($sql);
            while ($rows->columnCount() && $row = $rows->fetch(PDO::FETCH_NUM)) echo '  ', json_encode($row), "\n";
        } catch (PDOException $e) {
            echo '  ', $e->getMessage(), "\n";
        }
    }
}
$read = fn(string $in) => [
    "SELECT * FROM {$in}three WHERE a MATCH 'first'",
    "SELECT a FROM {$in}four WHERE a MATCH 'note'",
    "SELECT * FROM {$in}five WHERE a MATCH 'other'",
    "SELECT count(*) FROM {$in}r",
    "SELECT count(*) FROM {$in}i",
];
$texts = "SELECT sql FROM sqlite_schema WHERE sql LIKE 'CREATE VIRTUAL%' ORDER BY name";

ask(new PDO("sqlite:$file"), $texts, ...$read(''));
$db = new PDO('sqlite::memory:');
$db->exec('PRAGMA page_size = 512');
ask($db, "ATTACH '$argv[1]/capitals.db' AS o", ...$read('o.'));
ask($db, 'DETACH o');

echo "-- after VACUUM\n";
ask(new PDO("sqlite:$file"), 'VACUUM', "VACUUM INTO '$argv[1]/copy.db'", $texts);
ask(new PDO("sqlite:$file"), $texts, ...$read(''));
ask(new PDO("sqlite:$argv[1]/copy.db"), $texts, ...$read(''));

echo "-- made here\n";
$db = new SQLite3("$argv[1]/made.db");
$db->setAuthorizer(function (int $action, ...$of) {
    if ($action === SQLite3::CREATE_VTABLE) echo '  asked: ', json_encode($of), "\n";
    return SQLite3::OK;
});
$db->exec('CREATE VIRTUAL TABLE three USING FTS3(a)');
$db->setAuthorizer(null);
$db->close();
$db = new PDO("sqlite:$argv[1]/made.db");
for ($i = 0; $i < 2; $i++) {
    // Each of these was an error, in small letters too.
    ask($db, 'CREATE VIRTUAL TABLE IF NOT EXISTS four USING Fts4(a, tokenize=porter)');
    ask($db, 'CREATE VIRTUAL TABLE IF NOT EXISTS five USING fts5(a)');
    ask($db, 'CREATE VIRTUAL TABLE IF NOT EXISTS main.r USING RTREE(id, x0, x1)');
    ask($db, "INSERT INTO three VALUES('first note'), ('other note')", 'INSERT INTO four SELECT a FROM three', 'INSERT INTO five SELECT a FROM three');
}
ask($db, 'INSERT INTO r VALUES(1, 0, 5), (2, 6, 9)', 'CREATE VIRTUAL TABLE FIVE USING FTS5(a)', 'CREATE VIRTUAL TABLE six USING NoSuch(a)', "/* 6 */ CREATE VIRTUAL TABLE main . \"six\" USING [FTS5] /* a */ (\n a ) /* b */ ;");
$db = new PDO("sqlite:$argv[1]/made.db");
ask($db, $texts, "SELECT rowid, a FROM three WHERE a MATCH 'other'", "SELECT count(*) FROM four WHERE a MATCH 'notes'", "UPDATE five SET a = 'new note' WHERE a MATCH 'first'",
    'SELECT a FROM five ORDER BY rowid', 'SELECT id FROM r WHERE x0 > 5', 'DROP TABLE five', 'DROP TABLE r', 'DROP TABLE six', 'SELECT * FROM five');
$db = new PDO("sqlite:$argv[1]/made.db");
ask($db, $texts, 'PRAGMA integrity_check');
