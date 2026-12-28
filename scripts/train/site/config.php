<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
return [
    'name' => 'Training',
    'debug' => (bool) getenv('TRAIN_DEBUG'),
    'locale' => 'en',
    'per_page' => 10,
    'paths' => ['templates' => __DIR__ . '/templates', 'lang' => __DIR__ . '/lang', 'work' => TRAIN_WORK],
    'mysql' => array_filter([
        'host' => getenv('MYSQL_TEST_HOST'), 'user' => getenv('MYSQL_TEST_USER'),
        'password' => getenv('MYSQL_TEST_PASSWD'), 'database' => getenv('MYSQL_TEST_DB'),
    ]),
    'menu' => [
        ['label' => 'home', 'path' => '/', 'roles' => []],
        ['label' => 'articles', 'path' => '/articles', 'roles' => ['reader', 'editor']],
        ['label' => 'reports', 'path' => '/report', 'roles' => ['editor'], 'children' => [['label' => 'year', 'path' => '/report?by=year']]],
    ],
] + (is_file(TRAIN_WORK . '/local.php') ? include TRAIN_WORK . '/local.php' : []);
