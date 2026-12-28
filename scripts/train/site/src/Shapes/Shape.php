<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train\Shapes;

abstract class Shape
{
    use Tags;

    public const NAME = 'shape';
    public static int $count = 0;
    protected static array $all = [];
    public string $colour {
        get => strtoupper($this->colour);
        set(string $value) => trim($value);
    }

    public function __construct(string $colour)
    {
        $this->colour = $colour;
        self::$count++;
        static::$all[static::class] = (static::$all[static::class] ?? 0) + 1;
    }

    abstract public function area(): float;

    public function describe(): string
    {
        return ' ' . static::NAME . ' ' . $this->colour;
    }

    public static function made(): array
    {
        return array_keys(self::$all);
    }

    public function __get(string $name): mixed
    {
        return $name === 'area' ? $this->area() : throw new \LogicException("No $name");
    }

    public function __toString(): string
    {
        return $this->describe();
    }

    public function __clone(): void
    {
        $this->tags = [];
    }

    public function __destruct()
    {
        self::$count--;
    }
}
