<?php
// VACUUM INTO of a file whose tables WITHOUT ROWID SQLite made. Into two of
// them no row can be inserted here (made_without_rowid.php has the reason and
// the statements the file was made with), but the copy is a table like others.
require __DIR__ . '/ask.php';
$dir = $argv[1];
foreach (['made', 'other'] as $name) copy(__DIR__ . '/made_without_rowid.db', "$dir/$name.db");
$db = new PDO("sqlite:$dir/made.db");
$db->exec('CREATE TABLE log(what); CREATE TRIGGER logged AFTER INSERT ON log BEGIN INSERT INTO notes VALUES(new.what, NULL, 20); END;
    CREATE TRIGGER noted AFTER INSERT ON notes BEGIN INSERT INTO log SELECT new.note WHERE new.id < 20; END');

function look(string $file): void
{
    $copy = new PDO("sqlite:$file");
    ask($copy, 'PRAGMA integrity_check', 'SELECT * FROM plain ORDER BY a', 'SELECT * FROM names ORDER BY name', 'SELECT * FROM notes ORDER BY id', 'SELECT * FROM pairs ORDER BY b, a', 'SELECT * FROM codes ORDER BY id', "SELECT type, name FROM sqlite_schema WHERE type <> 'index' ORDER BY name");
}

chdir($dir);
ask($db, "VACUUM INTO 'one.db'");
look('one.db');
$copy = new PDO('sqlite:one.db');
ask($copy, "INSERT INTO notes VALUES('5', '6', 7)", "INSERT INTO pairs VALUES('7', 8, '9')", "INSERT INTO log VALUES('3')", 'SELECT * FROM notes ORDER BY id', 'SELECT * FROM pairs ORDER BY b, a', 'SELECT * FROM log', 'PRAGMA integrity_check');
$copy = null;

echo "-- prepared, twice\n";
$vacuum = $db->prepare('-- a copy
    VACUUM main /* of it */ INTO ?');
foreach (['two.db', 'three.db', 'three.db'] as $file) {
    try {
        $vacuum->execute([$file]);
        echo $file, ' ', md5_file($file) === md5_file('two.db') ? "written\n" : "another\n";
    } catch (PDOException $e) {
        echo '  ', $e->getMessage(), "\n";
    }
}
look('three.db');

echo "-- with an attached database\n";
ask($db, "ATTACH 'other.db' AS other", "VACUUM other INTO 'four.db'", "VACUUM INTO 'five.db'", 'BEGIN', "VACUUM INTO 'six.db'", 'COMMIT', 'DETACH other');
echo file_exists('six.db') ? "six.db is there\n" : "no six.db\n";
look('four.db');

echo "-- the file itself\n";
look('made.db');
ask($db, 'VACUUM', "INSERT INTO log VALUES('3')", "INSERT INTO notes VALUES('5', '6', 7)");
look('made.db');
