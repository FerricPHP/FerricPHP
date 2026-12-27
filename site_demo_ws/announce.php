<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// An ordinary page, not a WebSocket handler, that sends to every chat
// connection: any PHP code php-server runs can use the php_server_ws_*
// functions, pages and worker scripts included. From a shell:
//
//   curl -d text=hello http://127.0.0.1:8080/announce.php

if (!function_exists('php_server_ws_publish')) {
    http_response_code(503);
    header('Content-Type: text/plain');
    exit("This demo needs php-server: php-server -t site_demo_ws\n");
}

$sent = null;
if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    $text = trim(mb_substr(is_string($_POST['text'] ?? null) ? $_POST['text'] : '', 0, 500));
    if ($text === '') {
        http_response_code(400);
    } else {
        $sent = php_server_ws_publish('all', json_encode(
            ['type' => 'announce', 'text' => $text, 'time' => time()],
            JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE,
        ));
    }
    // A shell's curl gets one line; a browser gets the page again.
    if (!str_contains($_SERVER['HTTP_ACCEPT'] ?? '', 'text/html')) {
        header('Content-Type: text/plain');
        echo $sent === null ? "nothing to send\n" : "sent to $sent connection" . ($sent === 1 ? '' : 's') . "\n";
        exit;
    }
}
$online = count(php_server_ws_members('all'));
?>
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Announce — php-server WebSocket demo</title>
<link rel="stylesheet" href="style.css">
</head>
<body>
<header>
  <a href="./">← demos</a>
  <h1>Announce</h1>
</header>
<main class="narrow">
  <p>This is an ordinary PHP page. Posting the form runs
    <code>php_server_ws_publish('all', …)</code>, which sends the text to
    every open chat connection, whatever room it is in.</p>
  <p><?= $online ?> chat connection<?= $online === 1 ? ' is' : 's are' ?> open now.
    <a href="chat.html" target="_blank">Open the chat</a> in another tab or two first.</p>
<?php if ($sent !== null): ?>
  <p class="notice">Sent to <?= $sent ?> connection<?= $sent === 1 ? '' : 's' ?>.</p>
<?php elseif ($_SERVER['REQUEST_METHOD'] === 'POST'): ?>
  <p class="notice bad">There was nothing to send.</p>
<?php endif ?>
  <form method="post" class="card">
    <label>Announcement <textarea name="text" rows="3" maxlength="500" required></textarea></label>
    <button>Send to every chat</button>
  </form>
  <p>From a shell: <code>curl -d text=hello <?= htmlspecialchars(
      (($_SERVER['HTTPS'] ?? '') !== '' ? 'https' : 'http') . '://' . ($_SERVER['HTTP_HOST'] ?? '127.0.0.1:8080')
  ) ?>/announce.php</code></p>
</main>
</body>
</html>
