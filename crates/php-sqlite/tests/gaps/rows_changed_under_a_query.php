<?php // A row of a WITHOUT ROWID table that is changed while a query is on it comes again if it sorts after the old one
$statements = [
    "REPLACE INTO t(a, b) VALUES(3, 'new')", "REPLACE INTO t(a, b) VALUES(3, 'vv')", "REPLACE INTO t(a, b) VALUES(3, 'v3')",
    "UPDATE t SET b = 'zz' WHERE a = 3", "UPDATE t SET b = 'a' WHERE a = 3", 'UPDATE t SET b = NULL WHERE a = 3',
    "UPDATE t SET b = x'00' WHERE a = 3", 'UPDATE t SET b = 5 WHERE a = 3', "UPDATE t SET b = 'V3' WHERE a = 3",
    "UPDATE t SET c = 'zz' WHERE a = 3", "UPDATE t SET b = 'zz', c = 1 WHERE a = 3",
    "REPLACE INTO t(a, b) SELECT 3, 'zz'", "INSERT INTO t(a, b) VALUES(3, 'x') ON CONFLICT(a) DO UPDATE SET b = 'zz'",
    "UPDATE t SET b = b || 'z'", "UPDATE t SET b = 'zz' WHERE a > 2", "UPDATE t SET a = a + 1000 WHERE a = 3",
    "UPDATE t SET a = 3.5 WHERE a = 3", 'DELETE FROM t WHERE a = 3', "DELETE FROM t WHERE a = 3; INSERT INTO t(a, b) VALUES(3, 'zz')",
    "DELETE FROM t WHERE a = 4; UPDATE t SET b = 'zz' WHERE a = 3", "INSERT INTO t(a, b) VALUES(3.5, 'between')",
    "UPDATE t SET b = hex(zeroblob(3000)) WHERE a = 3",
];
$tables = [
    'one more column' => 'CREATE TABLE t(a PRIMARY KEY, b, c DEFAULT 0) WITHOUT ROWID',
    'key last' => 'CREATE TABLE t(c DEFAULT 0, b, a PRIMARY KEY) WITHOUT ROWID',
    'key descending' => 'CREATE TABLE t(a, b, c DEFAULT 0, PRIMARY KEY(a DESC)) WITHOUT ROWID',
    'nocase' => 'CREATE TABLE t(a PRIMARY KEY, b COLLATE NOCASE, c DEFAULT 0) WITHOUT ROWID',
    'unique' => 'CREATE TABLE t(a PRIMARY KEY, b UNIQUE, c DEFAULT 0) WITHOUT ROWID',
    'an index' => 'CREATE TABLE t(a PRIMARY KEY, b, c DEFAULT 0) WITHOUT ROWID; CREATE INDEX i ON t(b)',
    'rowid' => 'CREATE TABLE t(a INTEGER PRIMARY KEY, b, c DEFAULT 0)',
];
$queries = ['SELECT a, b, c FROM t', 'SELECT a, b, c FROM t ORDER BY a DESC', "SELECT a, b, c FROM t WHERE a >= 2 AND b <> 'q'",
    "SELECT a, b, c FROM t WHERE b > 'v' ORDER BY b"];
foreach ($tables as $name => $sql) {
    foreach ([5, 400] as $count) {
        foreach ($queries as $query) {
            foreach ($statements as $statement) {
                foreach ([false, true] as $within) {
                    $d = new SQLite3(':memory:');
                    $d->enableExceptions(true);
                    $d->exec("$sql; WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < $count) INSERT INTO t(a, b) SELECT i, 'v' || i FROM n");
                    if ($within) {
                        $d->exec('BEGIN');
                    }
                    $result = $d->query($query);
                    $seen = [];
                    for ($after = -1; count($seen) < 9 && $row = $result->fetchArray(SQLITE3_NUM);) {
                        if ($after >= 0 || $row[0] == 3) {
                            $seen[] = $row[0] . '=' . substr(var_export($row[1], true), 0, 12) . ($row[2] ? "/$row[2]" : '');
                        }
                        if (++$after === 0 && $row[0] != 3) {
                            $after = -1;
                        } elseif ($after === 0) {
                            try {
                                $d->exec($statement);
                            } catch (Exception $e) {
                                $seen[] = $e->getMessage();
                            }
                        }
                    }
                    $line = implode(' ', $seen);
                    if (!$within) {
                        $outside = $line;
                        echo "$name, $count, $query, $statement: $line\n";
                    } elseif ($line !== $outside) {
                        echo "  in a transaction: $line\n";
                    }
                    $result->finalize();
                    if ($d->querySingle('PRAGMA integrity_check') !== 'ok') {
                        echo "  not ok\n";
                    }
                }
            }
        }
    }
}
