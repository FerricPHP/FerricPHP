<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// The echo demo's WebSocket handler, for ws://HOST/echo.
//
// It runs per event (no 'persistent' => true): php-server runs this file
// afresh for each event of a connection (the handshake, every message, the
// close), each time as a request on a clean PHP VM, as it runs a page
// (opcache keeps the file compiled). Nothing left in PHP variables lasts
// from one event to the next, so the message count is kept with
// php_server_ws_set() instead, where it lasts as long as the connection.

return [
    'open' => function (int $id): bool {
        php_server_ws_set($id, 'count', '0');
        php_server_ws_send($id, "Connected as #$id. Send anything; send 'bye' to have the server close.");
        return true;
    },

    'message' => function (int $id, string $data, bool $binary): void {
        static $calls = 0;   // a clean VM for every event: always 1 here
        $calls++;
        $count = (int) php_server_ws_get($id, 'count') + 1;
        php_server_ws_set($id, 'count', (string) $count);

        if ($binary) {
            php_server_ws_send($id, $data, true);   // binary goes back as binary
        } elseif ($data === 'bye') {
            php_server_ws_close($id, 1000, 'bye from the server');
        } else {
            php_server_ws_send($id, "echo #$count: $data (static \$calls: $calls)");
        }
    },

    // error_log() goes to the server's standard error.
    'close' => function (int $id, int $code, string $reason): void {
        error_log("echo: #$id closed with $code" . ($reason === '' ? '' : " ($reason)"));
    },
];
