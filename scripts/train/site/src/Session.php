<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Session
{
    private const FLASH = '_flash';

    public static function start(): self
    {
        if (session_status() !== PHP_SESSION_ACTIVE) {
            session_name('TRAIN');
            session_start(['cookie_httponly' => true, 'use_strict_mode' => false, 'save_path' => TRAIN_WORK]);
        }
        $_SESSION['visits'] = ($_SESSION['visits'] ?? 0) + 1;
        $_SESSION['first'] ??= date(DATE_ATOM);
        return new self();
    }

    public function get(string $name, mixed $default = null): mixed
    {
        return $_SESSION[$name] ?? $default;
    }

    public function set(string $name, mixed $value): void
    {
        if ($value === null) {
            unset($_SESSION[$name]);
        } else {
            $_SESSION[$name] = $value;
        }
    }

    public function flash(string $message, string $kind = 'info'): void
    {
        $_SESSION[self::FLASH][$kind][] = $message;
    }

    public function flashed(): array
    {
        $messages = $_SESSION[self::FLASH] ?? [];
        unset($_SESSION[self::FLASH]);
        return $messages;
    }

    public function token(): string
    {
        return $_SESSION['token'] ??= bin2hex(random_bytes(16));
    }

    public function close(): void
    {
        if ($_SESSION['visits'] > 50) {
            session_regenerate_id(true);
            $_SESSION = [];
        }
        session_write_close();
    }
}
