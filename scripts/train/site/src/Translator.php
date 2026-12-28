<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Translator
{
    private array $lines = [];

    public function __construct(private readonly string $folder, private string $locale = 'en')
    {
    }

    public function get(string $key, array $replace = []): string
    {
        $lines = $this->lines[$this->locale] ??= require "$this->folder/$this->locale.php";
        $line = path_get($lines, $key);
        if (!is_string($line)) {
            return $key;
        }
        if ($replace === []) {
            return $line;
        }
        if (array_is_list($replace)) {
            return vsprintf($line, $replace);
        }
        $pairs = [];
        foreach ($replace as $name => $value) {
            $pairs[":$name"] = (string) $value;
        }
        return strtr($line, $pairs);
    }

    public function choice(string $key, int $count): string
    {
        foreach (explode('|', $this->get($key)) as $part) {
            if (preg_match('/^\{(\d+)\}\s*(.*)$/s', $part, $m) && (int) $m[1] === $count) {
                return $m[2];
            }
            if (preg_match('/^\[(\d+),(\d+|\*)\]\s*(.*)$/s', $part, $m) && $count >= (int) $m[1] && ($m[2] === '*' || $count <= (int) $m[2])) {
                return str_replace(':count', (string) $count, $m[3]);
            }
        }
        return $key;
    }
}
