<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train\Shapes;

final class Square extends Shape
{
    public const NAME = 'square';

    public function __construct(private readonly float $side, string $colour = 'black')
    {
        parent::__construct($colour);
    }

    public function area(): float
    {
        return $this->side * $this->side;
    }

    public function describe(): string
    {
        return parent::describe() . "/{$this->side}";
    }
}
