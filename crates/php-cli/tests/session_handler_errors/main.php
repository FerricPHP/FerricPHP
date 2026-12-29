<?php // main.php CASE: a save handler fails, or a destructor runs, inside a session function
class Handler implements SessionHandlerInterface, SessionIdInterface, SessionUpdateTimestampHandlerInterface
{
    public function __construct(private array $fail = [], private string $name = 'handler') {}
    public function __destruct() { echo "{$this->name} destroyed\n"; }
    private function run(string $method, mixed $result): mixed
    {
        echo "$method, status ", session_status(), "\n";
        switch ($this->fail[$method] ?? '') {
            case 'type': return 'text';
            case 'exit': exit(3);
            case 'throw': throw new Exception("in $method");
            case 'fatal': eval('class Handler {}');
        }
        return $result;
    }
    public function open(string $path, string $name): bool { return $this->run('open', true); }
    public function close(): bool { return $this->run('close', true); }
    #[ReturnTypeWillChange]
    public function read(string $id) { return $this->run('read', ''); }
    #[ReturnTypeWillChange]
    public function write(string $id, string $data) { return $this->run('write', true); }
    #[ReturnTypeWillChange]
    public function destroy(string $id) { return $this->run('destroy', true); }
    public function gc(int $max_lifetime): int|false { return 0; }
    public function create_sid(): string { return $this->run('create_sid', 'id'); }
    public function validateId(string $id): bool { return $this->run('validateId', true); }
    #[ReturnTypeWillChange]
    public function updateTimestamp(string $id, string $data) { return $this->run('updateTimestamp', true); }
}
class Item
{
    public function __construct(public string $name) {}
    public function __destruct() { echo "{$this->name} destroyed, status ", session_status(), "\n"; }
}
function start(array $fail, bool $register = false): void
{
    ob_start(); // the warnings of a session function don't count as sent headers
    session_set_save_handler(new Handler($fail), $register);
    session_start();
    $_SESSION['a'] = 1;
}
ini_set('session.use_cookies', '0');
ini_set('session.cache_limiter', '');
register_shutdown_function(function () { echo 'shutdown function, status ', session_status(), "\n"; });
[$case, $method, $how] = explode('-', $argv[1]) + ['', '', ''];
switch ($case) {
    case 'end': // the session is written after the script
        start([$method => $how]);
        break;
    case 'registered': // by the shutdown function of session_set_save_handler()
        start([$method => $how], true);
        break;
    case 'close':
        start([$method => $how]);
        var_dump(session_write_close());
        break;
    case 'destroy':
        start([$method => $how]);
        var_dump(session_destroy());
        break;
    case 'decode':
        start([$method => $how]);
        var_dump(session_decode('b|broken'));
        break;
    case 'regenerate':
        start([$method => $how]);
        var_dump(session_regenerate_id(true));
        break;
    case 'order': // destructors run where the module lets go of an object
        ob_start();
        $_SESSION['item'] = new Item('variable of before');
        session_set_save_handler(new Handler(name: 'first'), false);
        session_set_save_handler(new Handler(name: 'second'), false);
        echo "start\n";
        session_start();
        $_SESSION['item'] = new Item('replaced');
        session_decode('item|i:1;');
        $_SESSION['item'] = new Item('broken');
        session_decode('item');
        session_start();
        $_SESSION['item'] = new Item('unset');
        session_unset();
        echo "unset\n";
        break;
    case 'function': // a session function that is a shutdown function itself
        start([$method => $how]);
        register_shutdown_function('session_regenerate_id', true);
        break;
    case 'numeric': // a key the serializers can't write
        ini_set('session.serialize_handler', $method);
        start([]);
        $_SESSION[7] = 1;
        var_dump(session_decode($how));
        break;
}
echo "end\n";
