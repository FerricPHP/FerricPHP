<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// The chat's WebSocket handler, for ws://HOST/chat?name=NAME&room=ROOM.
//
// It is persistent ('persistent' => true below): php-server runs this file
// once and keeps what it returned, so $users and $history live as long as
// the server does, and every connection to /chat shares them. (Leave
// 'persistent' out and each event runs the file afresh, as ws/echo.php does.)
//
// The messages are JSON. From the browser:
//   {"type": "say", "text": "..."}     a message to the room
//   {"type": "join", "room": "..."}    a move to another room
// To the browser:
//   {"type": "welcome", "id", "name", "room", "history", "users"}
//   {"type": "message", "name", "text", "time"}
//   {"type": "system", "text", "time"}    someone came or went
//   {"type": "users", "users"}            who is in the room now
//   {"type": "announce", "text", "time"}  from announce.php, an ordinary page
//
// A chat room ROOM is the php-server room "chat:ROOM". Every connection is
// also in the room "all", which announce.php sends to.

$keep = 50;       // messages kept per room, for those who come later
$maxText = 500;   // characters in a message

$users = [];      // connection id => ['name' => string, 'room' => string]
$history = [];    // chat room => its last $keep messages

$json = static fn (array $msg): string
    => json_encode($msg, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
$send = static fn (int $id, array $msg): bool => php_server_ws_send($id, $json($msg));
$publish = static fn (string $room, array $msg): int
    => php_server_ws_publish("chat:$room", $json($msg));

$validName = static fn (string $s): bool => preg_match('/^[\p{L}\p{N} _.\-]{1,20}$/u', $s) === 1;
$validRoom = static fn (string $s): bool => preg_match('/^[a-z0-9_\-]{1,20}$/', $s) === 1;

// The names of who is in a room, from php-server's members of it.
$names = static function (string $room) use (&$users): array {
    $names = [];
    foreach (php_server_ws_members("chat:$room") as $id) {
        $names[] = $users[$id]['name'] ?? '?';
    }
    natcasesort($names);
    return array_values($names);
};

// Sends a message to a room and keeps it for later arrivals.
$say = static function (string $room, array $msg) use (&$history, $keep, $publish): void {
    $history[$room][] = $msg;
    if (count($history[$room]) > $keep) {
        array_shift($history[$room]);
    }
    $publish($room, $msg);
};

$enter = static function (int $id, string $room) use (&$users, &$history, $send, $publish, $say, $names): void {
    $users[$id]['room'] = $room;
    php_server_ws_join($id, "chat:$room");
    $send($id, [
        'type' => 'welcome',
        'id' => $id,
        'name' => $users[$id]['name'],
        'room' => $room,
        'history' => $history[$room] ?? [],
        'users' => $names($room),
    ]);
    $say($room, ['type' => 'system', 'text' => $users[$id]['name'] . ' joined', 'time' => time()]);
    $publish($room, ['type' => 'users', 'users' => $names($room)]);
};

$leave = static function (int $id) use (&$users, $publish, $say, $names): void {
    $room = $users[$id]['room'];
    php_server_ws_leave($id, "chat:$room");
    $say($room, ['type' => 'system', 'text' => $users[$id]['name'] . ' left', 'time' => time()]);
    $publish($room, ['type' => 'users', 'users' => $names($room)]);
};

return [
    'persistent' => true,

    // The opening handshake. It runs as the HTTP request it is, so $_GET is
    // the URL's query. Returning false refuses the connection with what this
    // printed (here a 400); a browser only sees that the connection failed.
    'open' => static function (int $id) use (&$users, $validName, $validRoom, $enter): bool {
        $name = trim(is_string($_GET['name'] ?? null) ? $_GET['name'] : '');
        $room = is_string($_GET['room'] ?? null) ? $_GET['room'] : 'lobby';
        if (!$validName($name) || !$validRoom($room)) {
            http_response_code(400);
            header('Content-Type: text/plain');
            echo "Give a name of 1 to 20 letters, digits, spaces, '_', '.' or '-',\n",
                "and a room of 1 to 20 of a-z, 0-9, '_' and '-'.\n";
            return false;
        }
        $users[$id] = ['name' => $name, 'room' => $room];
        php_server_ws_join($id, 'all');
        $enter($id, $room);
        return true;
    },

    'message' => static function (int $id, string $data, bool $binary) use (&$users, $maxText, $validRoom, $say, $enter, $leave): void {
        $msg = $binary ? null : json_decode($data, true);
        if (!is_array($msg)) {
            return;
        }
        switch ($msg['type'] ?? '') {
            case 'say':
                $text = trim(mb_substr(is_string($msg['text'] ?? null) ? $msg['text'] : '', 0, $maxText));
                if ($text !== '') {
                    $say($users[$id]['room'], [
                        'type' => 'message',
                        'name' => $users[$id]['name'],
                        'text' => $text,
                        'time' => time(),
                    ]);
                }
                break;
            case 'join':
                $room = is_string($msg['room'] ?? null) ? $msg['room'] : '';
                if ($validRoom($room) && $room !== $users[$id]['room']) {
                    $leave($id);
                    $enter($id, $room);
                }
                break;
        }
    },

    // The connection is gone: the browser closed it, it was lost, or the
    // server is shutting down.
    'close' => static function (int $id) use (&$users, $leave): void {
        if (isset($users[$id])) {
            $leave($id);
            unset($users[$id]);
        }
    },
];
