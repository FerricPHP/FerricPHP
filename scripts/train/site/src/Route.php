<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Route
{
    private static array $names = [];
    private array $middleware = [];
    private ?string $pattern = null;

    public function __construct(private array $methods, public readonly string $path, public readonly mixed $action)
    {
    }

    public function name(string $name): static
    {
        self::$names[$name] = $this;
        return $this;
    }

    public function with(string ...$middleware): static
    {
        array_push($this->middleware, ...$middleware);
        return $this;
    }

    public function middleware(): array
    {
        return $this->middleware;
    }

    public function match(string $method, string $path): ?array
    {
        if (!in_array($method, $this->methods, true)) {
            return null;
        }
        $this->pattern ??= '#^' . preg_replace_callback('/\{(\w+)(?::([^{}]+))?\}/', static fn (array $m): string => "(?<$m[1]>" . ($m[2] ?? '[^/]+') . ')', $this->path) . '$#';
        if (!preg_match($this->pattern, $path, $matches)) {
            return null;
        }
        return array_filter($matches, 'is_string', ARRAY_FILTER_USE_KEY);
    }

    public static function url(string $name, array $parameters = []): string
    {
        $route = self::$names[$name] ?? throw new \OutOfBoundsException("No route $name");
        $url = preg_replace_callback('/\{(\w+)[^}]*\}/', function (array $m) use (&$parameters): string {
            $value = $parameters[$m[1]] ?? '';
            unset($parameters[$m[1]]);
            return rawurlencode((string) $value);
        }, $route->path);
        return $parameters ? $url . '?' . http_build_query($parameters) : $url;
    }
}
