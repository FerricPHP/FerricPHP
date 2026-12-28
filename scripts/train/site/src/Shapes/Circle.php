<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train\Shapes;

class Circle extends Shape
{
    public const NAME = 'circle';

    public function __construct(protected float $radius, string $colour = 'green')
    {
        parent::__construct($colour);
    }

    public static function unit(): static
    {
        return new static(1.0);
    }

    public function area(): float
    {
        return M_PI * $this->radius ** 2;
    }
}
