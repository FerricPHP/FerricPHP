<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Request
{
    public ?Session $session = null;
    public array $attributes = [];
    private ?array $headers = null;

    private function __construct(public readonly string $method, public readonly string $path, private array $query, private array $body, private array $server, private array $cookies)
    {
    }

    public static function fromGlobals(): self
    {
        $path = parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH) ?: '/';
        $body = $_POST;
        if (str_contains($_SERVER['CONTENT_TYPE'] ?? '', 'json')) {
            $body = json_decode(file_get_contents('php://input') ?: '[]', true, 16) ?? [];
        }
        return new self(strtoupper($_SERVER['REQUEST_METHOD'] ?? 'GET'), rawurldecode(rtrim($path, '/')) ?: '/', $_GET, $body, $_SERVER, $_COOKIE);
    }

    public function input(string $name, mixed $default = null): mixed
    {
        return $this->body[$name] ?? $this->query[$name] ?? $default;
    }

    public function integer(string $name, int $default = 0, int $min = PHP_INT_MIN, int $max = PHP_INT_MAX): int
    {
        $value = filter_var($this->input($name, $default), FILTER_VALIDATE_INT);
        return $value === false ? $default : max($min, min($max, $value));
    }

    public function only(string ...$names): array
    {
        return array_intersect_key($this->body + $this->query, array_flip($names));
    }

    public function header(string $name): ?string
    {
        if ($this->headers === null) {
            $this->headers = [];
            foreach ($this->server as $key => $value) {
                if (strncmp($key, 'HTTP_', 5) === 0) {
                    $this->headers[strtolower(str_replace('_', '-', substr($key, 5)))] = $value;
                }
            }
        }
        return $this->headers[strtolower($name)] ?? null;
    }

    public function cookie(string $name): ?string
    {
        return isset($this->cookies[$name]) && is_string($this->cookies[$name]) ? $this->cookies[$name] : null;
    }

    public function wantsJson(): bool
    {
        return (bool) preg_match('~\bapplication/(?:[\w.]+\+)?json\b~i', $this->header('Accept') ?? '');
    }

    public function url(array $change = []): string
    {
        $query = http_build_query(array_filter(array_replace($this->query, $change), static fn ($v) => $v !== null && $v !== ''));
        return $this->path . ($query === '' ? '' : "?$query");
    }
}
