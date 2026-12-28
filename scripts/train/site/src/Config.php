<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use ArrayAccess;
use Countable;
use IteratorAggregate;
use Traversable;

/** Settings, by dotted path: as an array, as properties and by method. */
final class Config implements ArrayAccess, Countable, IteratorAggregate
{
    private array $changed = [];

    public function __construct(private array $items = [])
    {
    }

    public function get(string $path, mixed $default = null): mixed
    {
        return path_get($this->items, $path, $default);
    }

    public function offsetExists(mixed $offset): bool
    {
        return path_get($this->items, $offset) !== null;
    }

    public function offsetGet(mixed $offset): mixed
    {
        return path_get($this->items, $offset);
    }

    public function offsetSet(mixed $offset, mixed $value): void
    {
        $this->changed[$offset] = true;
        path_set($this->items, $offset, $value);
    }

    public function offsetUnset(mixed $offset): void
    {
        unset($this->items[$offset], $this->changed[$offset]);
    }

    public function __get(string $name): mixed
    {
        return $this->items[$name] ?? null;
    }

    public function __isset(string $name): bool
    {
        return isset($this->items[$name]);
    }

    public function __set(string $name, mixed $value): void
    {
        $this[$name] = $value;
    }

    public function __unset(string $name): void
    {
        unset($this[$name]);
    }

    public function count(): int
    {
        return count($this->items);
    }

    public function getIterator(): Traversable
    {
        foreach ($this->items as $name => $value) {
            yield $name => $value;
        }
    }
}
