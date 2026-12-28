<?php
// A statement runs on the database as it is then, also when another process
// changed the file after the statement was prepared or after its last run.
$file = $argv[1] . '/shared.db';

// What another process does: it writes the pages it changed into the file.
function other(string $file, string $sql): void
{
    copy($file, "$file.new");
    $db = new SQLite3("$file.new");
    @$db->exec($sql);
    $db->close();
    $to = fopen($file, 'r+');
    fwrite($to, file_get_contents("$file.new"));
    ftruncate($to, filesize("$file.new"));
    fclose($to);
    unlink("$file.new");
}

function made(string $file): void
{
    @unlink($file);
    $db = new SQLite3($file);
    $db->exec("CREATE TABLE names(id INTEGER PRIMARY KEY, name UNIQUE); CREATE TABLE log(what);
        INSERT INTO names(name) VALUES('Ada'), ('Bob'); CREATE VIEW v AS SELECT name FROM names");
    $db->close();
}

function open(string $file, bool $pdo): SQLite3|PDO
{
    $db = $pdo ? new PDO("sqlite:$file") : new SQLite3($file);
    if (!$pdo) {
        $db->enableExceptions(true);
    }
    return $db;
}

function run(SQLite3Stmt|PDOStatement $statement): string
{
    try {
        $result = $statement->execute();
        $names = $rows = [];
        if ($statement instanceof PDOStatement) {
            for ($i = 0; $i < $statement->columnCount(); $i++) {
                $names[] = $statement->getColumnMeta($i)['name'];
            }
            $rows = $names ? $statement->fetchAll(PDO::FETCH_NUM) : [];
            $statement->closeCursor();
        } else {
            for ($i = 0; $i < $result->numColumns(); $i++) {
                $names[] = $result->columnName($i);
            }
            while ($names && $row = $result->fetchArray(SQLITE3_NUM)) {
                $rows[] = $row;
            }
            $result->finalize();
        }
        return $names ? implode(',', $names) . ' ' . json_encode($rows) : 'done';
    } catch (Exception $e) {
        return preg_replace('/^(Unable to execute statement|SQLSTATE.*?: \d+ ?):? ?/', '', $e->getMessage());
    }
}

function left(string $file): string
{
    $db = new SQLite3($file);
    $all = [];
    foreach (['names', 'log', 'prices'] as $table) {
        $rows = [];
        for ($r = @$db->query("SELECT * FROM $table"); $r && $row = $r->fetchArray(SQLITE3_NUM);) {
            $rows[] = $row;
        }
        $all[] = json_encode($rows);
    }
    return implode(' ', $all) . ' ' . $db->querySingle('PRAGMA integrity_check');
}

$statements = [
    'INSERT INTO names(name) VALUES(:name)',
    'UPDATE names SET name = name || :name WHERE id > 1',
    'DELETE FROM names WHERE name < :name',
    'SELECT * FROM names WHERE name <> :name',
    'SELECT count(*), max(name) FROM names',
    'INSERT INTO log SELECT * FROM v',
];
$changes = [
    'a row' => "INSERT INTO names(name) VALUES('Eve')",
    'many rows' => 'WITH n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000) INSERT INTO log SELECT zeroblob(50) FROM n; DELETE FROM log',
    'another table in its place' => 'DROP TABLE names; CREATE TABLE prices(amount INTEGER, currency)',
    'the table made anew' => "CREATE TABLE more(x); DROP TABLE names; CREATE TABLE last(x); CREATE TABLE names(name, id, age DEFAULT 9); INSERT INTO names VALUES('Zoe', 5, 7)",
    'a column' => 'ALTER TABLE names ADD COLUMN age DEFAULT 3',
    'a column renamed' => 'ALTER TABLE names RENAME COLUMN name TO called',
    'triggers' => "CREATE TRIGGER i AFTER INSERT ON names BEGIN INSERT INTO log VALUES('+' || new.name); END; CREATE TRIGGER u AFTER UPDATE ON names BEGIN INSERT INTO log VALUES('=' || new.name); END; CREATE TRIGGER d AFTER DELETE ON names BEGIN INSERT INTO log VALUES('-' || old.name); END",
    'an index' => "CREATE UNIQUE INDEX one ON names(name < 'B')",
    'the view' => 'DROP VIEW v; CREATE VIEW v AS SELECT id FROM names',
];
foreach ($changes as $what => $change) {
    echo "== $what\n";
    foreach ($statements as $i => $sql) {
        foreach (['first run', 'second run', 'in a transaction'] as $n => $when) {
            made($file);
            $db = open($file, ($i + $n) % 2 === 1);
            if ($n === 2) {
                $db->exec('BEGIN');
            }
            $statement = $db->prepare($sql);
            if (str_contains($sql, ':name')) {
                $statement->bindValue(':name', 'Cleo');
            }
            $before = $n === 1 ? run($statement) . ', ' : '';
            other($file, $change);
            $after = run($statement);
            if ($n === 2) {
                $after .= ', ' . ($db->exec('COMMIT') === false ? 'not committed' : 'committed');
            }
            $statement = $db = null;
            echo "$sql, $when: $before$after | ", left($file), "\n";
        }
    }
}

echo "== an authorizer is asked again\n";
made($file);
$db = open($file, false);
$asked = [];
$db->setAuthorizer(function (int $action, ?string $a, ?string $b) use (&$asked) {
    $asked[] = "$action $a $b";
    return $a === 'log' && $action === SQLite3::INSERT ? SQLite3::DENY : SQLite3::OK;
});
$insert = $db->prepare("INSERT INTO names(name) VALUES('Cleo')");
echo count($asked), ' ';
$asked = [];
other($file, $changes['triggers']);
echo run($insert), ' ', implode(', ', $asked), "\n";
$insert->close();
$db->close();
echo left($file), "\n";

echo "== a blob and a schema that others change\n";
made($file);
$db = open($file, false);
echo $db->querySingle('SELECT count(*) FROM names'), "\n";
other($file, "INSERT INTO names VALUES(7, 'Gus')");
$blob = $db->openBlob('names', 'name', 7);
echo stream_get_contents($blob), "\n";
fclose($blob);
$db->exec('BEGIN');
other($file, "CREATE TABLE prices(amount INTEGER, currency)");
echo $db->exec("INSERT INTO prices VALUES(1, 'CHF')") ? 'done' : 'failed', "\n";
$db->exec('COMMIT');
$db->close();
echo left($file), "\n";

echo "== another connection of this process\n";
foreach (['delete', 'wal'] as $mode) {
    made($file);
    $db = open($file, false);
    $db->querySingle("PRAGMA journal_mode = $mode");
    $insert = $db->prepare("INSERT INTO names(name) VALUES('Cleo')");
    $select = $db->prepare('SELECT * FROM names');
    $all = run($select);
    $two = open($file, true);
    $two->exec($changes['a column'] . ';' . $changes['triggers']);
    echo "$mode: $all ", run($insert), ' ', run($select), "\n";
    $two->exec($changes['another table in its place']);
    echo run($insert), ', ', run($select), "\n";
    $insert->close();
    $select->close();
    $db->close();
    $two = null;
    echo left($file), "\n";
}
