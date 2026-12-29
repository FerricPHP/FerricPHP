<?php
// Three connections use one database in turns, and one of them another one
// too: each sees what the others have done, in whatever order it comes. Random
// statements, the same for each seed; a line for each run, or all statements
// and answers of the run that is named in RUN. RUNS=1-300 runs more of them:
// in 38 of those we answer "database is locked" where SQLite needs no lock, or
// tell another journal_mode in a transaction whose statements changed nothing.
[, $dir] = $argv;
$one = (string) getenv('RUN');
$run = function (int $seed) use ($dir): string {
    mt_srand($seed);
    $file = "$dir/$seed.db";
    $says = '';
    foreach ([$file, "$file.2"] as $name) {
        $d = new PDO("sqlite:$name");
        $d->exec('PRAGMA page_size = ' . [512, 1024, 4096][$seed % 3] . '; CREATE TABLE t(id INTEGER PRIMARY KEY, a, b); CREATE INDEX tb ON t(b)');
        $d = null;
    }
    $open = function (int $i) use ($file): PDO {
        $d = new PDO("sqlite:$file", options: [PDO::ATTR_TIMEOUT => 0, PDO::ATTR_ERRMODE => PDO::ERRMODE_SILENT]);
        // Whoever has the file locked now is in the way.
        $d->exec('PRAGMA synchronous = OFF');
        if ($i === 2) $d->exec("ATTACH '$file.2' AS o");
        $d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
        return $d;
    };
    $all = [$open(0), $open(1), $open(2)];
    for ($n = 0; $n < 120; $n++) {
        $i = mt_rand(0, 2);
        // In a transaction, writing to o locks main for reading (not in SQLite).
        $t = $i === 2 && mt_rand(0, 2) === 0 && !$all[2]->inTransaction() ? 'o.t' : 't';
        [$x, $y] = [mt_rand(1, 60), mt_rand(0, 99)];
        $q = match (mt_rand(0, 27)) {
            0, 1, 2, 3 => "INSERT INTO $t(a, b) VALUES (zeroblob($x * 9), $y)",
            4 => "INSERT INTO $t(a, b) VALUES (zeroblob($x * 400), $y)",
            5, 6 => "UPDATE $t SET b = b + 1 WHERE b < $y",
            7 => "UPDATE $t SET a = zeroblob($x) WHERE id % 5 = $y % 5",
            8, 9 => "DELETE FROM $t WHERE id = $x",
            10 => "DELETE FROM $t WHERE b > $y",
            11, 12, 13 => "SELECT count(*), sum(b), sum(length(a)), max(id) FROM $t",
            14 => "SELECT count(*) FROM $t WHERE b BETWEEN $x AND $y",
            15 => 'BEGIN',
            16 => 'BEGIN IMMEDIATE',
            17, 18, 19 => 'COMMIT',
            20 => 'ROLLBACK',
            21 => "CREATE TABLE IF NOT EXISTS u$y(c)",
            22 => "SELECT group_concat(name) FROM (SELECT name FROM sqlite_master ORDER BY name)",
            23 => 'VACUUM',
            24 => "PRAGMA user_version = $y",
            25 => 'PRAGMA user_version',
            26 => 'PRAGMA journal_mode = ' . ['delete', 'wal', 'persist', 'truncate'][$y % 4],
            27 => 'close',
        };
        if ($q === 'close') {
            $all[$i] = null;
            $all[$i] = $open($i);
            continue;
        }
        try {
            $answer = json_encode($all[$i]->query($q)->fetchAll(PDO::FETCH_NUM));
        } catch (PDOException $e) {
            $answer = $e->getMessage();
        }
        $says .= "$i $q: $answer\n";
    }
    $all = null;
    $d = $open(2);
    foreach (['PRAGMA integrity_check', 'SELECT count(*), sum(b), sum(length(a)) FROM t', 'SELECT count(*), sum(b) FROM o.t'] as $q) {
        $says .= "$q: " . json_encode($d->query($q)->fetchAll(PDO::FETCH_NUM)) . "\n";
    }
    $d = null;
    array_map(unlink(...), glob("$file*"));
    return $says;
};
if ($one !== '') exit($run((int) $one));
[$from, $to] = array_map(intval(...), explode('-', (string) getenv('RUNS') ?: '41-66'));
for ($seed = $from; $seed <= $to; $seed++) {
    $says = $run($seed);
    echo $seed, ' ', substr(md5($says), 0, 8), ' ', substr_count($says, 'locked'), ' locked, ', strrchr(rtrim($says), "\n"), "\n";
}
