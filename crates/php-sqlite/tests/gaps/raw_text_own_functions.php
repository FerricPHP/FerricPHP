<?php
// An application's own like(), glob() and regexp(), and functions with the names
// of SQLite's: they get the bytes of a text that isn't UTF-8, what they say
// counts, and SQLite's own aren't asked, by either extension.
$texts = ["\xe9", "caf\xe9", "caf\u{e9}", "Z\xfcrich \xe4 ", "\x80\x80a", "\xf3\xb0\xfc", "\u{F00E9}", "\u{F0100}x", "a\u{1f600}\xe9b", "\xff\xe9", 'plain', ''];
$patterns = ["\xe9", "%\xe9", "caf_", "*\xe9*", "[\x80-\xff]*", "\u{F00E9}%", 'plain', "\xfc%", ''];
$x = fn(string $s): string => "CAST(X'" . bin2hex($s) . "' AS TEXT)";
$asked = [];
// Says yes or no by the bytes, so that no answer of SQLite's own looks the same.
$own = fn(string $name): Closure => function (...$args) use ($name, &$asked) {
    $what = "$name(" . implode(', ', array_map(fn($a) => $a === null ? 'NULL' : bin2hex((string) $a), $args)) . ')';
    $asked[$what] = true;
    return crc32($what) & 1;
};
$bytes = fn(string $name): Closure => function (...$args) use ($name) {
    return "$name\xe9" . strrev((string) $args[0]) . count($args);
};

foreach (['SQLite3', 'PDO'] as $extension) {
    $db = $extension === 'PDO' ? new Pdo\Sqlite('sqlite::memory:') : new SQLite3(':memory:');
    $rows = function (string $sql) use ($db): string {
        $result = $db->query($sql);
        if ($result instanceof PDOStatement) {
            $all = $result->fetchAll(PDO::FETCH_NUM);
        } else {
            for ($all = []; $result && $row = $result->fetchArray(SQLITE3_NUM); ) {
                $all[] = $row;
            }
        }
        return implode(' ', array_map(fn($row) => implode(',', $row), $all));
    };
    $say = function (string $what, string $sql) use ($rows, &$asked): void {
        $asked = [];
        $found = $rows($sql);
        ksort($asked);
        echo "  $what: $found; asked ", count($asked), ' ', md5(implode("\n", array_keys($asked))), "\n";
    };
    $make = [$db, 'createFunction'];
    $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT); CREATE INDEX i ON t(a); CREATE TABLE p(b TEXT)');
    foreach ($texts as $text) {
        $db->exec("INSERT INTO t(a) VALUES({$x($text)})");
    }
    foreach ($patterns as $pattern) {
        $db->exec("INSERT INTO p VALUES({$x($pattern)})");
    }
    // SQLite can be built to take no BLOB for a text in LIKE and GLOB (SQLITE_LIKE_DOESNT_MATCH_BLOBS),
    // so only an own function is asked about one.
    $all = function (string $when, array $own) use ($say, $patterns, $x): void {
        echo "$when\n";
        foreach (['LIKE', 'NOT LIKE', 'GLOB', 'NOT GLOB'] as $operator) {
            $say($operator, "SELECT p.rowid, group_concat(id) FROM p JOIN t ON a $operator b GROUP BY 1 ORDER BY 1");
            foreach ([1, 4, 5] as $i) {
                $say("$operator, a literal", "SELECT id FROM t WHERE a $operator {$x($patterns[$i])} ORDER BY id");
                if (!in_array(strtolower(substr($operator, -4)), $own)) {
                    continue;
                }
                $say("$operator, a BLOB", "SELECT id FROM t WHERE a $operator X'" . bin2hex($patterns[$i]) . "' ORDER BY id");
            }
        }
        $say('ESCAPE', "SELECT p.rowid, group_concat(id) FROM p JOIN t ON a LIKE b ESCAPE {$x("\xe9")} GROUP BY 1 ORDER BY 1");
        $say('like(), glob()', 'SELECT sum(like(b, a)), sum(glob(b, a)), sum(like(a, b)), sum(glob(a, b)) FROM p, t');
    };
    $all("$extension, SQLite's own", []);
    $make('glob', $own('glob'), 2);
    $all("$extension, own glob()", ['glob']);
    $make('like', $own('like'), 2);
    $all("$extension, own like() of two", ['glob', 'like']);
    $make('like', $own('like of 3'), 3);
    $make('regexp', $own('regexp'), 2);
    $all("$extension, own like() of three", ['glob', 'like']);
    $say('REGEXP', 'SELECT p.rowid, group_concat(id) FROM p JOIN t ON a REGEXP b GROUP BY 1 ORDER BY 1');
    $say('NOT REGEXP', 'SELECT p.rowid, group_concat(id) FROM p JOIN t ON a NOT REGEXP b GROUP BY 1 ORDER BY 1');
    foreach (['length(a)' => 1, 'substr(a, 2)' => 2, 'substr(a, 1, 2)' => 3, "instr(a, {$x("\xe9")})" => 2, "trim(a, {$x("\xe9")})" => 2, 'upper(a)' => 1, 'hex(a)' => 1, "replace(a, {$x("\xe9")}, 'e')" => 3] as $call => $count) {
        $name = strstr($call, '(', true);
        $before = $rows("SELECT hex($call) FROM t ORDER BY id");
        $make($name, $bytes($name), $count);
        $after = $rows("SELECT $call FROM t ORDER BY id");
        echo "  $call: ", $name === 'hex' ? md5($before) : $before, ', then ', bin2hex($after), "\n";
    }
    $db = null;
}
