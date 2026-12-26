<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// The WebSocket demo's front page. Run it with
//
//   php-server -t site_demo_ws
//
// and open http://127.0.0.1:8080/. The handlers are in ws/: a WebSocket
// request for /chat runs ws/chat.php, one for /echo runs ws/echo.php.

$live = function_exists('php_server_ws_members');
$online = $live ? count(php_server_ws_members('all')) : 0;
?>
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>php-server WebSocket demo</title>
<link rel="stylesheet" href="style.css">
</head>
<body>
<header>
  <h1>php-server WebSocket demo</h1>
</header>
<main class="narrow">
<?php if (!$live): ?>
  <p class="notice bad">WebSockets are off: run this directory with php-server,
    <code>php-server -t site_demo_ws</code>, which finds the handlers in its
    <code>ws</code> directory.</p>
<?php endif ?>
  <p>The WebSockets here are served by php-server itself, with the PHP in
    <code>ws/</code> handling them on PHP threads of the server. No daemon or
    proxy is involved.</p>

  <div class="cards">
    <a class="card link" href="chat.html">
      <h2>Chat</h2>
      <p>Rooms, who is in them, and the last 50 messages for anyone joining
        later. <code>ws/chat.php</code> is <b>persistent</b>: it runs once
        and its variables hold the chat's state.</p>
      <p class="muted"><?= $online ?> connection<?= $online === 1 ? '' : 's' ?> open now.
        Open it in two tabs and talk to yourself.</p>
    </a>
    <a class="card link" href="echo.html">
      <h2>Echo</h2>
      <p>Text and binary messages sent back. <code>ws/echo.php</code> runs
        <b>per event</b>: each message is a fresh request, and what lasts
        between them is kept with <code>php_server_ws_set()</code>.</p>
    </a>
    <a class="card link" href="announce.php">
      <h2>Announce</h2>
      <p>An ordinary page that sends a message to every chat connection
        with <code>php_server_ws_publish()</code>. So can any PHP code the
        server runs.</p>
    </a>
  </div>

  <p class="muted">How it all works: <code>high-performance-server.md</code>
    at the top of the repository.</p>
</main>
</body>
</html>
