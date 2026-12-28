<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** Values without a property of their own. */
trait HasExtra
{
    protected array $extra = [];
    private static int $reads = 0;

    public function __get(string $name): mixed
    {
        self::$reads++;
        $method = 'get' . ucfirst($name);
        return method_exists($this, $method) ? $this->$method() : $this->extra[$name] ?? null;
    }

    public function __set(string $name, mixed $value): void
    {
        $this->extra[$name] = $value;
    }

    public function __isset(string $name): bool
    {
        return isset($this->extra[$name]);
    }

    public function __unset(string $name): void
    {
        unset($this->extra[$name]);
    }

    public function __call(string $method, array $arguments): mixed
    {
        if (str_starts_with($method, 'with')) {
            $copy = clone $this;
            $copy->extra[lcfirst(substr($method, 4))] = $arguments[0] ?? true;
            return $copy;
        }
        throw new \BadMethodCallException(static::class . "::$method()");
    }
}
