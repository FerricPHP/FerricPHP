<?php
// The journal of a process that died, longer than the memory a script may have:
// 2 GB, nearly all of them a hole.
require __DIR__ . '/ask.php';
chdir($argv[1]);
$d = new PDO('sqlite:a.db');
ask($d, 'pragma page_size = 512', 'create table t(v)', "insert into t values('before')");
$d = null;
$pages = str_split(file_get_contents('a.db'), 512);
$journal = pack('NNNNNN', count($pages), 7, count($pages), 512, 512, 0);
$journal = str_pad("\xd9\xd5\x05\xf9\x20\xa1\x63\xd7" . $journal, 512, "\0");
foreach ($pages as $i => $page) {
    $sum = 7 + ord($page[512 - 200]) + ord($page[512 - 400]);
    $journal .= pack('N', $i + 1) . $page . pack('N', $sum);
}
$d = new PDO('sqlite:a.db');
ask($d, "update t set v = 'half'");
$d = null;
file_put_contents('a.db-journal', $journal);
$f = fopen('a.db-journal', 'r+');
ftruncate($f, 2 << 30);
fclose($f);
ini_set('memory_limit', '64M');
ask(new PDO('sqlite:a.db'), 'select v from t', 'pragma integrity_check');
var_dump(file_exists('a.db-journal'));
