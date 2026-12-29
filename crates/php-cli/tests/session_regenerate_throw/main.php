<?php
// session_regenerate_id() while a value of $_SESSION can't be written: argv is
// the directory of the session files, the serializer, what goes wrong and how,
// the save handler and whether there is an error handler.
[, $dir, $serializer, $what, $how, $handler, $errors] = $argv;
$armed = false;
function fail($what) {
    global $armed;
    if (!$armed || $what !== $GLOBALS['what']) {
        return;
    }
    $armed = false;
    echo "[$what]";
    if ($GLOBALS['how'] === 'exit') {
        exit;
    }
    throw new Exception($what);
}
class Sleep {
    public $v = 1;
    function __sleep() { fail('sleep'); return ['v']; }
}
class Serialize {
    public $v = 1;
    function __serialize(): array { fail('serialize'); return ['v' => $this->v]; }
}
class Handler extends SessionHandler {
    function write($id, $data): bool { echo '[write]'; return parent::write($id, $data); }
}
ini_set('session.serialize_handler', $serializer);
if ($handler === 'user') {
    session_set_save_handler(new Handler, false);
}
session_save_path($dir);
session_id('oldsession');
session_start();
$_SESSION['a']++;
$_SESSION['sleep'] = new Sleep;
$_SESSION['serialize'] = [1, new Serialize];
if ($what === 'closure') {
    $_SESSION['c'] = function () {};
}
if ($what === 'key') {
    $_SESSION['a|b'] = 1;
}
$_SESSION['z'] = 3;
register_shutdown_function(function () use ($dir) {
    unset($_SESSION['c'], $_SESSION['a|b']);
    echo "\n", session_status() === PHP_SESSION_ACTIVE ? 'active' : 'closed';
    echo session_id() === 'oldsession' ? ' with the old ID' : ' with a new ID';
    echo ', the old session is ', flock(fopen("$dir/sess_oldsession", 'r'), LOCK_EX | LOCK_NB) ? 'free' : 'locked', "\n";
});
if ($errors === 'handler') {
    set_error_handler(function ($level, $message) { echo "[error handler: $message]"; });
}
$armed = true;
try {
    var_dump(session_regenerate_id());
} catch (Exception $e) {
    echo ' caught ', $e->getMessage();
}
