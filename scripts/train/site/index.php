<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// The front controller of the program scripts/train/site.py trains the build's layout on:
// a small site that does what PHP applications do for a request, written for this from the
// language reference and the manual's function index. It is modelled on no application.
declare(strict_types=1);

use Train\App;
use Train\Request;

define('TRAIN_START', hrtime(true));
define('TRAIN_WORK', getenv('TRAIN_WORK') ?: sys_get_temp_dir());

spl_autoload_register(static function (string $class): void {
    if (str_starts_with($class, 'Train\\')) {
        $file = __DIR__ . '/src/' . strtr(substr($class, 6), '\\', '/') . '.php';
        if (is_file($file)) {
            require $file;
        }
    }
});
require_once __DIR__ . '/functions.php';

$app = new App(require __DIR__ . '/config.php');
$app->run(Request::fromGlobals())->send();
