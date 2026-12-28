<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Response
{
    private array $headers = ['Content-Type' => 'text/html; charset=UTF-8'];
    private array $cookies = [];

    public function __construct(private string $body = '', private int $status = 200)
    {
    }

    public static function json(mixed $data, int $status = 200): self
    {
        $flags = JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE;
        return (new self(json_encode($data, $flags), $status))->header('Content-Type', 'application/json');
    }

    public static function redirect(string $to, int $status = 302): self
    {
        return (new self('', $status))->header('Location', $to);
    }

    public function header(string $name, string $value): static
    {
        $this->headers[$name] = $value;
        return $this;
    }

    public function cookie(string $name, string $value, int $days = 0): static
    {
        $this->cookies[$name] = [$value, $days];
        return $this;
    }

    public function send(): void
    {
        http_response_code($this->status);
        if ($this->status === 200 && strlen($this->body) > 100) {
            $tag = '"' . md5($this->body) . '"';
            $this->headers['ETag'] = $tag;
            if (($_SERVER['HTTP_IF_NONE_MATCH'] ?? '') === $tag) {
                http_response_code(304);
                $this->body = '';
            } elseif (function_exists('gzencode') && str_contains($_SERVER['HTTP_ACCEPT_ENCODING'] ?? '', 'gzip')) {
                $this->body = gzencode($this->body, 6);
                $this->headers['Content-Encoding'] = 'gzip';
                $this->headers['Vary'] = 'Accept-Encoding';
            }
        }
        foreach ($this->headers as $name => $value) {
            header("$name: $value", true);
        }
        foreach ($this->cookies as $name => [$value, $days]) {
            setcookie($name, $value, ['expires' => $days ? time() + 86400 * $days : 0, 'path' => '/', 'httponly' => true, 'samesite' => 'Lax']);
        }
        echo $this->body;
    }
}
