<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train\Shapes;

final class Point
{
    public function __construct(public readonly int $x, public readonly int $y)
    {
    }

    public function withX(int $x): self
    {
        return new self($x, $this->y);
    }

    public function label(): ?self
    {
        return $this->x > 100 ? $this : null;
    }

    public function __serialize(): array
    {
        return [$this->x, $this->y];
    }

    public function __unserialize(array $data): void
    {
        [$this->x, $this->y] = $data;
    }
}
