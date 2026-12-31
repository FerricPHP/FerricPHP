<?php
// When a reader closes its stream: with its last reference, whoever has it,
// and where among the destructors.
class Told {
    public $context; private $at = 0; private $name; const XML = '<r><x/><y>text</y></r>';
    function stream_open($p, $m, $o, &$q) { $this->name = substr($p, 7); echo "[open $this->name]"; return true; }
    function stream_read($n) { $s = substr(self::XML, $this->at, $n); $this->at += strlen($s); return $s; }
    function stream_eof() { return $this->at >= strlen(self::XML); }
    function stream_stat() { return []; }
    function stream_close() { echo "[close $this->name]"; }
    function __destruct() { echo "[~wrapper $this->name]"; }
}
class User { function __construct(public $name, public $r = null) {} function __destruct() { echo "[~$this->name]"; } }
class MyReader extends XMLReader { public $called; function __destruct() { echo "[~reader $this->called]"; } }
abstract class NoReader extends XMLReader { }
stream_wrapper_register('told', 'Told');
function reader($name, $class = 'XMLReader') { return $class::fromStream(fopen("told://$name", 'r')); }

$r = reader('a'); $second = $r; $r = null; echo ' one left '; $second = null; echo " none\n";
$h = fopen('told://b', 'r'); $r = XMLReader::fromStream($h); $r->read(); $r->close(); echo ' ', get_resource_type($h), ' '; $h = null; echo "\n";
$r = reader('c'); $r->read(); $r = reader('d'); echo " replaced\n"; $r = null; echo "\n";
$r = reader('e'); $r->read(); $node = $r->expand(); $r = null; echo ' ', $node->nodeName, " stays\n"; $node = null;
$r = reader('f'); $r->read(); $r->XML('<other/>'); $r->read(); echo ' ', $r->name, "\n"; $r = null;
try { (function () { $r = reader('g'); throw new Exception('thrown'); })(); } catch (Exception $e) { echo ' ', $e->getMessage(), ' '; } $e = null; echo "\n";
try { XMLReader::fromStream(fopen('told://h', 'r'), 'none'); } catch (ValueError $e) { echo ' ', $e->getMessage(), "\n"; } $e = null; echo "\n";
try { reader('i', 'NoReader'); } catch (Error $e) { echo ' ', $e->getMessage(), "\n"; } $e = null; echo "\n";
$u = new User('cycle'); $u->r = [$u, reader('j')]; $u = null; gc_collect_cycles(); echo "\n";

$left = fn() => count(get_resources()); $before = $left();
$f = fopen('php://temp', 'w+'); echo 'php://temp ', $left() - $before; $f = null; echo ' then ', $left() - $before, "\n";
$f = fopen('data:,abc', 'r'); echo 'data: ', $left() - $before; $f = null; echo ' then ', $left() - $before, "\n";
$f = stream_socket_server('tcp://127.0.0.1:0'); echo 'server ', $left() - $before; $f = null; echo ' then ', $left() - $before, "\n";
$r = XMLReader::fromStream(tmpfile()); echo 'reader ', $left() - $before; $r = null; echo ' then ', $left() - $before, "\n";

$a = new User('a', reader('in a')); $h = fopen('told://handle', 'r'); $shared = XMLReader::fromStream($h);
$mine = reader('mine', 'MyReader'); $mine->called = 'mine'; $b = new User('b'); $shared->read(); echo "\nend: ";
