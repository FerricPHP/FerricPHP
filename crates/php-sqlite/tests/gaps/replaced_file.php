<?php
// A database is replaced by another one while a connection has it open: closing
// that connection must not touch the log of the new one, whose last user died.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['rename', 'unlink'] as $how) {
    echo "== $how\n";
    $old = new PDO('sqlite:app.db');
    ask($old, 'pragma journal_mode = wal', 'create table t(v)', 'insert into t values(1)');
    $new = new PDO('sqlite:new.db');
    ask($new, 'create table t(v)', 'insert into t values(100)');
    $new = null;
    if ($how === 'unlink') unlink('app.db');
    unlink('app.db-wal');
    unlink('app.db-shm');
    rename('new.db', 'app.db');
    [$ours, $theirs] = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
    $other = pcntl_fork();
    if ($other === 0) {
        $d = new PDO('sqlite:app.db');
        ask($d, 'pragma journal_mode = wal', 'insert into t values(101)', 'insert into t values(102)');
        fwrite($theirs, "written\n");
        while (true) sleep(10);
    }
    echo fgets($ours);
    $old = null;
    clearstatcache();
    echo implode(' ', glob('app.db*')), "\n";
    posix_kill($other, SIGKILL);
    pcntl_waitpid($other, $status);
    ask(new PDO('sqlite:app.db'), 'select v from t', 'pragma integrity_check');
    array_map(unlink(...), glob('app.db*'));
}
