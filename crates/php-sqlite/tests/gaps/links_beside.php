<?php // Links in the place of a journal, a log or its index: SQLite does not write where they lead to.
require __DIR__ . '/ask.php';
chdir($argv[1]);
mkdir('out');
foreach (['delete' => 'journal', 'persist' => 'journal', 'truncate' => 'journal', 'wal' => 'wal', 'WAL' => 'shm'] as $mode => $suffix) {
    foreach (['there', 'missing'] as $how) {
        $f = strtolower("$mode-$suffix-$how");
        $d = new PDO("sqlite:$f.db");
        ask($d, "pragma journal_mode = $mode", 'create table t(a)');
        $d = null;
        @unlink("$f.db-$suffix");
        symlink("out/$f", "$f.db-$suffix");
        if ($how === 'there') file_put_contents("out/$f", 'text of somebody else');
        echo "== $f\n";
        $d = new PDO("sqlite:$f.db");
        ask($d, "pragma journal_mode = $mode", 'insert into t values(1)', 'select * from t');
        $d = null;
        echo '  ', is_file("out/$f") ? file_get_contents("out/$f") : 'no file', is_link("$f.db-$suffix") ? ', the link is there' : '', "\n";
    }
}
$d = new PDO('sqlite:a.db');
$d->exec('create table t(a)');
symlink('out/copy', 'copy.db-wal');
symlink('a.db', 'link.db');
ask(new PDO('sqlite:link.db'), 'insert into t values(1)', 'select * from t');
echo implode(' ', glob('out/*')), "\n";
