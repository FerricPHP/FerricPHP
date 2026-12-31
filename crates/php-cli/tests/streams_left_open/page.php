<?php
// What a stream leaves once it is closed: descriptors, memory; and when a
// reader closes the stream it reads.
class Told {
    public $context; private $at = 0; const XML = '<r><x/><y>text</y></r>';
    function stream_open($p, $m, $o, &$q) { return true; }
    function stream_read($n) { $s = substr(self::XML, $this->at, $n); $this->at += strlen($s); return $s; }
    function stream_eof() { return $this->at >= strlen(self::XML); }
    function stream_stat() { return []; }
    function stream_close() { echo 'closed '; }
}
stream_wrapper_register('told', 'Told');
$r = XMLReader::fromStream(fopen('told://a', 'r')); echo 'made '; $r->read(); echo $r->name, ' '; while ($r->read()); echo 'read '; $r = null; echo "gone\n";
$r = XMLReader::fromStream(fopen('told://a', 'r')); $r->read(); $r->close(); echo "after close()\n";
$h = fopen('told://a', 'r'); $r = XMLReader::fromStream($h); $r = null; echo 'the reader is gone '; $h = null; echo "the handle too\n";
$svg = '<?xml version="1.0"?><svg width="10" height="20" xmlns="http://www.w3.org/2000/svg"/>';
$file = tempnam(sys_get_temp_dir(), 'left'); file_put_contents($file, $svg);
$ways = [
    'XMLReader::fromStream()' => function () use ($file) { $r = XMLReader::fromStream(fopen($file, 'r')); $r->read(); },
    'getimagesize() of an SVG' => fn() => getimagesize($file)[0], 'getimagesizefromstring()' => fn() => getimagesizefromstring($svg)[1],
    'stream_socket_server()' => function () { stream_socket_server('tcp://127.0.0.1:0'); },
    'a server closed' => function () { fclose(stream_socket_server('tcp://127.0.0.1:0')); },
    'php://temp' => function () { fwrite(fopen('php://temp', 'w+'), 'text'); }, 'data:' => fn() => file_get_contents('data:,text'),
];
$open = fn() => count(scandir('/proc/self/fd'));
foreach ($ways as $name => $way) {
    for ($i = 0; $i < 40; $i++) $way();
    $fds = $open(); $bytes = memory_get_usage();
    for ($i = 0; $i < 200; $i++) $way();
    $bytes = memory_get_usage() - $bytes;
    echo $name, ': ', $open() - $fds, ' descriptors, ', $bytes < 200 * 16 ? 'nothing' : 'memory', " left\n";
}
unlink($file);
