<?php // Triggers of temp that use tables of main and of an attached file, while another connection has one of these for writing, in both journal modes.
$trigger = fn (string $body, string $on = 'insert on x') => "CREATE TEMP TRIGGER ti AFTER $on BEGIN $body; END";
$cases = [
    'writes to main' => [$trigger('INSERT INTO u VALUES (new.a)'), 'INSERT INTO x VALUES (1)'],
    'by a trigger that it fires' => [
        'CREATE TEMP TRIGGER tj AFTER INSERT ON y BEGIN INSERT INTO u VALUES (new.a); END',
        $trigger('INSERT INTO y VALUES (new.a + 1)'),
        'INSERT INTO x VALUES (1)',
    ],
    'empties a table of main' => [$trigger('DELETE FROM u', 'DELETE ON x'), 'INSERT INTO u VALUES (4)', 'DELETE FROM x'],
    'changes a row of main' => [$trigger('UPDATE u SET a = new.a', 'UPDATE ON x'), 'INSERT INTO u VALUES (4)', 'UPDATE x SET a = 5'],
    'in a transaction' => [
        $trigger('INSERT INTO u VALUES (new.a)'),
        'BEGIN',
        'INSERT INTO x VALUES (1)',
        'INSERT INTO x VALUES (2)',
        'COMMIT',
    ],
    'in savepoints' => [
        $trigger('INSERT INTO u VALUES (new.a)'),
        'SAVEPOINT a',
        'INSERT INTO x VALUES (1)',
        'SAVEPOINT b',
        'INSERT INTO x VALUES (2)',
        'ROLLBACK TO b',
        'INSERT INTO x VALUES (3)',
        'RELEASE a',
    ],
    'rolled back' => [
        $trigger('INSERT INTO u VALUES (new.a)'),
        'BEGIN',
        'INSERT INTO x VALUES (1)',
        'ROLLBACK',
        'INSERT INTO x VALUES (2)',
    ],
    'raises an error after it' => [
        $trigger("INSERT INTO u VALUES (3); SELECT raise(ABORT, 'no')"),
        'INSERT INTO x VALUES (1)',
    ],
    'returns a row' => [$trigger('INSERT INTO u VALUES (3)'), 'INSERT INTO x VALUES (1) RETURNING a'],
    'on a table of main' => [$trigger('INSERT INTO u VALUES (new.a)', 'INSERT ON t'), 'INSERT INTO t VALUES (1)'],
    'on a table of the attached file' => [$trigger('INSERT INTO u VALUES (new.a)', 'INSERT ON b.w'), 'INSERT INTO w VALUES (1)'],
    'on a table of the attached file, which it reads' => [
        $trigger('INSERT INTO u SELECT count(*) + new.a FROM w; UPDATE t SET a = 2', 'INSERT ON b.w'),
        'INSERT INTO t VALUES (1)',
        'INSERT INTO w VALUES (1)',
    ],
    'writes to the attached file' => [$trigger('INSERT INTO w VALUES (new.a)'), 'INSERT INTO x VALUES (1)'],
    'reads the attached file and writes to main' => [
        $trigger('INSERT INTO u SELECT count(*) + 40 FROM b.w'),
        'INSERT INTO x VALUES (1)',
    ],
    'only reads main' => [
        $trigger('INSERT INTO y SELECT count(*) FROM u'),
        'INSERT INTO x VALUES (1)',
        'SELECT a FROM y',
    ],
    'writes to temp only' => [
        $trigger('INSERT INTO y VALUES (7)'),
        'INSERT INTO x VALUES (1)',
        'SELECT a FROM y',
    ],
];
$dir = sys_get_temp_dir() . '/temp-triggers-' . getmypid();
mkdir($dir);
$files = ["$dir/a.db", "$dir/b.db"];
foreach (['delete', 'wal'] as $mode) {
    foreach ($cases as $name => $statements) {
        echo "== $mode: $name\n";
        foreach (['nobody', 'main', 'the attached file'] as $writer => $taken) {
            foreach (glob("$dir/*") as $file) {
                unlink($file);
            }
            foreach ([['t', 'u'], ['w']] as $i => $tables) {
                $db = new SQLite3($files[$i]);
                $db->exec("PRAGMA journal_mode=$mode");
                foreach ($tables as $table) {
                    $db->exec("CREATE TABLE $table(a)");
                }
                $db->close();
            }
            $db = new SQLite3($files[0]);
            $db->enableExceptions(true);
            $db->exec("ATTACH '$files[1]' AS b; CREATE TEMP TABLE x(a); CREATE TEMP TABLE y(a); INSERT INTO x VALUES (0)");
            $other = $writer ? new SQLite3($files[$writer - 1]) : null;
            $other?->exec('BEGIN IMMEDIATE');
            $said = [];
            foreach ($statements as $sql) {
                try {
                    $said[] = json_encode($db->querySingle($sql));
                } catch (Exception $e) {
                    $said[] = $e->getMessage();
                }
            }
            $other?->exec('COMMIT');
            $other?->close();
            $db->close();
            echo "$taken: ", implode(', ', $said), ' ->';
            foreach ([['t', 'u'], ['w']] as $i => $tables) {
                $db = new SQLite3($files[$i]);
                foreach ($tables as $table) {
                    echo " $table(", $db->querySingle("SELECT group_concat(a) FROM $table"), ')';
                }
                echo ' ', $db->querySingle('PRAGMA integrity_check');
                $db->close();
            }
            echo "\n";
        }
    }
}
array_map(unlink(...), glob("$dir/*"));
rmdir($dir);
