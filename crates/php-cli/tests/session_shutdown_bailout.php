<?php // a fatal error while the request ends, by where it is raised
class Stream {
    public $context;
    function stream_open($path, $mode, $options, &$opened) { return true; }
    function stream_close() { trigger_error('bailout in close', E_USER_ERROR); }
}
class Destructor { function __destruct() { trigger_error('bailout in destructor', E_USER_ERROR); } }
class Handler implements SessionHandlerInterface {
    function __construct(private $where) {}
    private function at($where) { if ($this->where === $where) trigger_error("bailout in $where", E_USER_ERROR); return true; }
    function open($path, $name): bool { return true; }
    function close(): bool { return $this->at('close handler'); }
    function read($id): string { return ''; }
    function write($id, $data): bool { return $this->at('write handler'); }
    function destroy($id): bool { return true; }
    function gc($max): int { return 0; }
    function create_sid(): string { return 'abc'; }
    function validateId($id): bool { return true; }
}
stream_wrapper_register('str', Stream::class);
[, $where, $keep] = $argv;
ini_set('session.use_cookies', '0');
ini_set('session.cache_limiter', '');
session_id('abc');
session_set_save_handler(new Handler($where), false);
session_start();
$_SESSION['a'] = match ($where) { 'stream' => fopen('str://a', 'w'), 'destructor' => new Destructor, default => 1 };
if ($keep === 'global') $global = $_SESSION['a'];
if ($keep !== 'kept') unset($_SESSION);
echo "end\n";
