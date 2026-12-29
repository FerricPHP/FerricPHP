<?php
// A CREATE ... IF NOT EXISTS of something that is there and a DROP ... IF EXISTS
// of something that isn't only read, so another connection may write meanwhile.
// Usage: nothing_to_do.php DIR [FILE SQL]
[, $dir] = $argv;
if (isset($argv[3])) {
    $db = new SQLite3($argv[2]);
    $db->busyTimeout(5000);
    exit($db->exec($argv[3]) ? 0 : 1);
}
const SCHEMA = "CREATE TABLE t(id INTEGER PRIMARY KEY, v);
    CREATE INDEX  i  ON t ( v );
    CREATE VIEW  w  AS  SELECT 1;
    CREATE TRIGGER  g  AFTER INSERT ON t BEGIN SELECT 1; END;
    INSERT INTO t(v) VALUES(1), (2)";
$number = 0;

function open(string $file, int $flags = SQLITE3_OPEN_READWRITE | SQLITE3_OPEN_CREATE): SQLite3
{
    $db = new SQLite3($file, $flags);
    $db->enableExceptions(true);
    return $db;
}

function fresh(string $mode): string
{
    global $dir, $number;
    $file = "$dir/" . $number++ . '.db';
    $db = open($file);
    $db->querySingle("PRAGMA journal_mode = $mode");
    $db->exec(SCHEMA);
    $db->close();
    return $file;
}

/** Runs SQL in another process. */
function elsewhere(string $file, string $sql): void
{
    global $dir;
    $args = [PHP_BINARY, '-d', 'memory_limit=1G', __FILE__, $dir, $file, $sql];
    passthru(implode(' ', array_map('escapeshellarg', $args)));
}

function attempt(callable $do): string
{
    global $dir;
    try {
        return json_encode($do());
    } catch (Exception $e) {
        return str_replace($dir, 'DIR', $e->getMessage());
    }
}

function rows(SQLite3 $db, string $sql): array
{
    $res = $db->query($sql);
    for ($rows = []; $row = $res->fetchArray(SQLITE3_NUM);) {
        $rows[] = implode('|', array_map(fn($v) => $v ?? 'NULL', $row));
    }
    return $rows;
}

$nothing = [
    'CREATE TABLE IF NOT EXISTS t(a)',
    'CREATE TABLE IF NOT EXISTS main.t(a)',
    '/* x */ create table if not exists T AS SELECT 1',
    'CREATE TABLE IF NOT EXISTS w(a)',
    'CREATE INDEX IF NOT EXISTS i ON t(v)',
    'CREATE UNIQUE INDEX IF NOT EXISTS main.i ON t(id, v)',
    'CREATE VIEW IF NOT EXISTS w AS SELECT 2',
    'CREATE VIEW IF NOT EXISTS t AS SELECT 2',
    'CREATE TRIGGER IF NOT EXISTS g AFTER INSERT ON t BEGIN SELECT 2; END',
    'CREATE VIRTUAL TABLE IF NOT EXISTS t USING fts5(a)',
    'CREATE VIRTUAL TABLE IF NOT EXISTS w USING fts5(a)',
    'CREATE TEMP TABLE IF NOT EXISTS x(a)',
    'CREATE TEMP VIEW IF NOT EXISTS y AS SELECT 2',
    'DROP TABLE IF EXISTS no',
    'DROP TABLE IF EXISTS main.no',
    'DROP INDEX IF EXISTS no',
    'DROP VIEW IF EXISTS no',
    'DROP TRIGGER IF EXISTS no',
];

foreach (['delete', 'wal'] as $mode) {
    foreach (['BEGIN IMMEDIATE; INSERT INTO t(v) VALUES(3)', 'BEGIN; SELECT * FROM t'] as $other) {
        echo "== $mode, beside $other\n";
        $file = fresh($mode);
        $db = open($file);
        $db->exec('CREATE TEMP TABLE x(a); CREATE TEMP VIEW y AS SELECT 1');
        $db->querySingle('SELECT count(*) FROM t');
        $writer = open($file);
        [$begin, $query] = explode('; ', $other);
        $writer->exec($begin);
        $res = $writer->query($query);
        if ($res->numColumns()) {
            $res->fetchArray();
        }
        foreach ($nothing as $sql) {
            echo $sql, ': ', attempt(fn() => $db->exec($sql)), ', ', attempt(function () use ($db, $sql) {
                $db->exec('BEGIN');
                try {
                    $db->exec($sql);
                    return $db->querySingle('SELECT count(*) FROM t');
                } finally {
                    $db->exec('COMMIT');
                }
            }), "\n";
        }
        $res->finalize();
        $writer->exec('COMMIT');
        echo implode("\n", rows($db, 'SELECT type, name, sql FROM sqlite_schema')), "\n";
        echo json_encode(rows($db, 'SELECT * FROM t')), json_encode(rows($db, 'SELECT * FROM w')), "\n";
        $db->close();
        $writer->close();
    }

    echo "== $mode, beside a query of its own\n";
    $file = fresh($mode);
    $db = open($file);
    $writer = open($file);
    foreach (['CREATE TABLE IF NOT EXISTS t(a)', 'CREATE INDEX IF NOT EXISTS i ON t(v)', 'DROP VIEW IF EXISTS no'] as $sql) {
        $res = $db->query('SELECT * FROM t');
        $first = $res->fetchArray(SQLITE3_NUM);
        echo $sql, ': ', attempt(fn() => $db->exec($sql)), ', ';
        echo json_encode([$first, $res->fetchArray(SQLITE3_NUM), $res->fetchArray(SQLITE3_NUM)]), "\n";
        $res->finalize();
    }

    echo "== $mode, in a transaction\n";
    foreach (['CREATE TABLE IF NOT EXISTS t(a)', 'CREATE INDEX IF NOT EXISTS i ON t(v)', 'DROP VIEW IF EXISTS no'] as $sql) {
        $db->exec('BEGIN');
        $db->exec($sql);
        if ($mode === 'wal') {
            echo $sql, ': ', attempt(fn() => $writer->exec('INSERT INTO t(v) VALUES(4)')), ', ';
        }
        $db->exec('COMMIT');
        echo attempt(fn() => $writer->exec('INSERT INTO t(v) VALUES(4)')), "\n";
    }
    echo $db->querySingle('SELECT count(*) FROM t'), "\n";
    $db->close();
    $writer->close();

    $again = [
        ['CREATE TABLE  IF NOT EXISTS  t ( a, b )', 'DROP TABLE t'],
        ['CREATE INDEX  IF NOT EXISTS  i  ON t ( v  DESC )', 'DROP INDEX i'],
        ['CREATE VIEW  IF NOT EXISTS  w  AS  SELECT 2', 'DROP VIEW w'],
        ['CREATE TRIGGER  IF NOT EXISTS  g  AFTER DELETE ON t BEGIN SELECT 2; END', 'DROP TRIGGER g'],
        ['DROP TABLE IF EXISTS u', 'CREATE TABLE u(a)'],
        ['DROP INDEX IF EXISTS j', 'CREATE INDEX j ON t(v)'],
    ];
    foreach (['the same connection', 'another connection', 'another process'] as $who) {
        // The schema of an attached file isn't read again when another process changes it.
        foreach ($who === 'another process' ? [''] : ['', 'p.'] as $attached) {
            echo "== $mode, $who changes the schema", $attached ? ' of an attached file' : '', "\n";
            foreach ($again as [$sql, $change]) {
                $sql = $attached ? preg_replace('/EXISTS +/', '$0p.', $sql) : $sql;
                foreach (['prepared', 'run before', 'exec'] as $how) {
                    $file = fresh($mode);
                    $db = open($attached ? fresh($mode) : $file);
                    if ($attached) {
                        $db->exec("ATTACH '$file' AS p");
                    }
                    $db->querySingle("SELECT count(*) FROM {$attached}t");
                    $stmt = $how === 'exec' ? null : $db->prepare($sql);
                    if ($how === 'run before') {
                        $stmt->execute();
                    }
                    if ($who === 'another process') {
                        elsewhere($file, $change);
                    } elseif ($who === 'another connection') {
                        $by = open($file);
                        $by->exec($change);
                        $by->close();
                    } else {
                        $db->exec(preg_replace('/^(DROP|CREATE) \w+ /', "$0$attached", $change));
                    }
                    echo "$sql ($how): ", attempt(fn() => $stmt ? $stmt->execute()->numColumns() : $db->exec($sql)), ' ';
                    echo json_encode(rows($db, "SELECT name, sql FROM {$attached}sqlite_schema ORDER BY rowid DESC LIMIT 1")), "\n";
                    $stmt?->close();
                    $db->close();
                }
            }
        }
    }
}

echo "== columns and changes\n";
$db = open(fresh('delete'));
$db->exec('CREATE TEMP TABLE x(a); CREATE TEMP VIEW y AS SELECT 1');
$db->exec('INSERT INTO t(v) VALUES(5), (6), (7)');
foreach ($nothing as $sql) {
    $stmt = $db->prepare($sql);
    echo $sql, ': ', attempt(fn() => [$stmt->readOnly(), $stmt->execute()->numColumns(), $db->changes()]), "\n";
    $stmt->close();
}
$db->close();

echo "== an attached file\n";
$other = fresh('delete');
$db = open(fresh('delete'));
$db->exec("ATTACH '$other' AS p");
$writer = open($other);
foreach (['ROLLBACK', 'BEGIN IMMEDIATE'] as $state) {
    if ($state !== 'ROLLBACK') {
        $writer->exec($state);
    }
    foreach ([
        'CREATE TABLE IF NOT EXISTS p.t(a)',
        'CREATE INDEX IF NOT EXISTS p.i ON t(v)',
        'CREATE VIEW IF NOT EXISTS p.w AS SELECT 2',
        'CREATE TRIGGER IF NOT EXISTS p.g AFTER INSERT ON t BEGIN SELECT 2; END',
        'CREATE VIRTUAL TABLE IF NOT EXISTS p.t USING fts5(a)',
        'DROP TABLE IF EXISTS p.no',
        'DROP TABLE IF EXISTS no',
        'CREATE TABLE IF NOT EXISTS t(a)',
        'DROP TABLE IF EXISTS nodb.no',
    ] as $sql) {
        echo "$state, $sql: ", attempt(fn() => $db->exec($sql)), "\n";
    }
}
$writer->exec('ROLLBACK');
$stmt = $db->prepare('CREATE INDEX  IF NOT EXISTS  p.i  ON t ( v  DESC )');
$stmt->execute();
$writer->exec('DROP INDEX i');
echo attempt(fn() => $stmt->execute()->numColumns()), "\n";
$stmt->close();
echo implode("\n", rows($db, 'SELECT name, sql FROM p.sqlite_schema')), "\n";
echo implode("\n", rows($db, 'SELECT name, sql FROM main.sqlite_schema')), "\n";
echo json_encode(rows($db, 'SELECT * FROM p.t')), "\n";
$writer->close();
$db->close();

echo "== nothing may be written\n";
$file = fresh('delete');
$db = open($file);
$db->exec('PRAGMA query_only = 1');
$only = open($file, SQLITE3_OPEN_READONLY);
$stmt = $db->prepare('DROP TABLE IF EXISTS u');
$stmt->execute();
$db->exec('PRAGMA case_sensitive_like = 1');
echo attempt(fn() => $stmt->execute()->numColumns()), "\n";
$new = ['CREATE TABLE IF NOT EXISTS new(a)', 'DROP TABLE IF EXISTS t', 'CREATE TABLE t(a)', 'DROP TABLE no'];
foreach ([...$nothing, ...$new] as $sql) {
    if (!str_contains($sql, 'TEMP')) {
        echo $sql, ': ', attempt(fn() => $db->exec($sql)), ', ', attempt(fn() => $only->exec($sql)), "\n";
    }
}
$writer = open($file);
$writer->exec('CREATE TABLE u(a)');
$writer->close();
echo attempt(fn() => $stmt->execute()->numColumns()), "\n";
$stmt->close();
$db->close();
$only->close();

echo "== errors\n";
$db = open(fresh('delete'));
foreach ([
    'CREATE TABLE t(a)',
    'CREATE INDEX i ON t(v)',
    'CREATE VIEW w AS SELECT 1',
    'CREATE TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END',
    'DROP TABLE no',
    'CREATE TABLE IF NOT EXISTS i(a)',
    'CREATE INDEX IF NOT EXISTS i ON no(v)',
    'CREATE INDEX IF NOT EXISTS t ON t(v)',
    'CREATE INDEX IF NOT EXISTS i ON t(nocol)',
    'CREATE TRIGGER IF NOT EXISTS g AFTER INSERT ON no BEGIN SELECT 1; END',
    'CREATE TABLE IF NOT EXISTS nodb.t(a)',
    'DROP TABLE IF EXISTS w',
    'DROP VIEW IF EXISTS t',
    'DROP TABLE IF EXISTS main.w',
    'CREATE TRIGGER IF NOT EXISTS g INSTEAD OF INSERT ON w BEGIN SELECT 1; END',
    'CREATE TRIGGER IF NOT EXISTS g INSTEAD OF INSERT ON no BEGIN SELECT 1; END',
    'CREATE TEMP TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END',
    'CREATE TRIGGER IF NOT EXISTS temp.g AFTER INSERT ON no BEGIN SELECT 1; END',
    'CREATE VIRTUAL TABLE IF NOT EXISTS t USING no_such_module(a)',
] as $sql) {
    echo $sql, ': ', attempt(fn() => $db->exec($sql)), "\n";
}
echo implode("\n", rows($db, 'SELECT type, name, sql FROM sqlite_schema')), "\n";
$db->close();

echo "== what looks like nothing\n";
$db = open("$dir/new.db");
$db->exec('PRAGMA auto_vacuum = 1');
$db->exec('CREATE VIRTUAL TABLE texts USING fts5(body)');
$db->exec("INSERT INTO texts VALUES('" . str_repeat('word ', 9000) . "')");
$db->exec('DROP TABLE texts');
echo 'free pages: ', $db->querySingle('PRAGMA freelist_count'), "\n";
$stmt = $db->prepare('DROP TABLE IF EXISTS later.t');
echo attempt(fn() => $stmt->execute()->numColumns()), "\n";
$db->exec("ATTACH ':memory:' AS later");
$db->exec('CREATE TABLE later.t(a)');
echo attempt(fn() => $stmt->execute()->numColumns()), ', ', json_encode(rows($db, 'SELECT name FROM later.sqlite_schema')), "\n";
$stmt->close();
$db->close();
