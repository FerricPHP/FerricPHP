<?php
// What a fatal error does at each place of the session's request shutdown:
// one in a save handler ends the handler, one where the session's data is
// released ends the process.
class H implements SessionHandlerInterface
{
    public function __construct(private string $fail) {}
    private function at(string $what): bool
    {
        echo "$what\n";
        if ($this->fail === $what) {
            trigger_error("in $what", E_USER_ERROR);
        }
        return true;
    }
    public function open($p, $n): bool { return $this->at('open'); }
    public function close(): bool { return $this->at('close'); }
    public function read($id): string { $this->at('read'); return ''; }
    public function write($id, $d): bool { return $this->at('write'); }
    public function destroy($id): bool { return $this->at('destroy'); }
    public function gc($t): int { return 0; }
    // (php-src master warns about a handler without these two.)
    public function create_sid(): string { return 'made'; }
    public function validateId($id): bool { return true; }
}
class S
{
    public $context;
    public static string $how = '';
    public function stream_open($p, $m, $o, &$op) { return true; }
    public function stream_write($d) { return strlen($d); }
    public function stream_close()
    {
        echo "stream_close\n";
        if (self::$how === 'fatal') {
            trigger_error('in stream_close', E_USER_ERROR);
        } elseif (self::$how === 'exit') {
            exit(3);
        } elseif (self::$how === 'throw') {
            throw new Exception('in stream_close');
        }
    }
}
[, $handler, S::$how] = $argv;
stream_wrapper_register('sd', S::class);
if ($handler !== 'files') {
    session_set_save_handler(new H($handler), false);
}
session_id('fixed');
session_start(['use_cookies' => 0, 'cache_limiter' => '']);
if (S::$how !== 'none') {
    $_SESSION['s'] = fopen('sd://x', 'w');
}
unset($_SESSION);
echo "end\n";
