<?php // The authorizer and statements on views with INSTEAD OF triggers: an UPDATE or DELETE reads the whole view
$base = "CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT, secret); INSERT INTO t VALUES(1, 1, 'x', 's'), (2, 2, 'y', 's'); CREATE TABLE log(x);
    CREATE VIEW v AS SELECT id, a, b AS c FROM t WHERE secret IS NOT NULL; CREATE VIEW w(x, y) AS SELECT a, max(c) FROM v GROUP BY a;
    CREATE TRIGGER i INSTEAD OF INSERT ON v WHEN new.a > 0 BEGIN INSERT INTO log VALUES(new.a); END; CREATE TRIGGER u INSTEAD OF UPDATE OF a ON v BEGIN INSERT INTO log VALUES(old.c); END;
    CREATE TRIGGER d INSTEAD OF DELETE ON v BEGIN INSERT INTO log VALUES(old.c); END; CREATE TRIGGER wd INSTEAD OF DELETE ON w BEGIN DELETE FROM v WHERE a = old.x; END;
    CREATE TRIGGER wu INSTEAD OF UPDATE ON w BEGIN INSERT INTO log VALUES(old.y); END; CREATE TRIGGER l AFTER INSERT ON log WHEN new.x = 5 BEGIN UPDATE v SET a = 0 WHERE id = 1; END;";
$statements = [
    'DELETE FROM v', "DELETE FROM v WHERE c = 'x'", 'DELETE FROM v WHERE id = 1 RETURNING a', "UPDATE v SET a = 7 WHERE c = 'x'", 'UPDATE v SET a = c', 'UPDATE v SET a = 7 RETURNING c',
    'DELETE FROM w WHERE x = 1', 'UPDATE w SET x = 1', 'INSERT INTO v(a) VALUES(1)', 'INSERT INTO v(a) SELECT x FROM w', 'INSERT INTO v(a) VALUES(1) RETURNING a', 'INSERT INTO log VALUES(5)', 'SELECT a FROM v',
];
$db = new SQLite3(':memory:');
$db->enableExceptions(true);
$db->exec($base);
foreach ($statements as $sql) {
    $asked = [];
    $db->setAuthorizer(function (...$args) use (&$asked) {
        $asked[] = implode(' ', array_map(fn($a) => $a ?? '-', $args));
        return SQLite3::OK;
    });
    $db->exec($sql);
    $asked = array_unique($asked);
    sort($asked);
    echo $sql, "\n    ", implode("\n    ", $asked), "\n";
    foreach (['t.secret', 't.b', 'v.c', 'v.a', 'log.x'] as $denied) {
        $db->setAuthorizer(null);
        $db->exec('DELETE FROM log');
        $db->setAuthorizer(fn($action, $a, $b) => $action === SQLite3::READ && "$a.$b" === $denied ? SQLite3::DENY : SQLite3::OK);
        try {
            $db->exec($sql);
            echo "  $denied denied: ok";
        } catch (Exception $e) {
            echo "  $denied denied: ", $e->getMessage();
        }
        $db->setAuthorizer(null);
        echo ', ', json_encode($db->querySingle('SELECT group_concat(x) FROM (SELECT x FROM log ORDER BY x)')), "\n";
    }
}
