<?php
// The parent has a transaction open and forks a helper that never touches the
// database. The parent is killed, the helper lives on: others can write.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['delete', 'wal'] as $mode) {
    [$ours, $theirs] = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
    $parent = pcntl_fork();
    if ($parent === 0) {
        $d = new PDO("sqlite:$mode.db");
        ask($d, "pragma journal_mode = $mode", 'create table t(v)', 'begin immediate', 'insert into t values(1)');
        $helper = pcntl_fork();
        if ($helper === 0) {
            while (true) sleep(10);
        }
        fwrite($theirs, "$helper\n");
        posix_kill(getmypid(), SIGKILL);
    }
    $helper = (int) fgets($ours);
    pcntl_waitpid($parent, $status);
    ask(new PDO("sqlite:$mode.db", null, null, [PDO::ATTR_TIMEOUT => 1]), 'insert into t values(2)', 'select v from t', 'pragma integrity_check');
    posix_kill($helper, SIGKILL);
}
