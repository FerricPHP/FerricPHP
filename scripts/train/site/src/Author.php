<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final readonly class Author implements \JsonSerializable
{
    public function __construct(public int $id, public string $name, public ?string $email = null)
    {
    }

    public function jsonSerialize(): array
    {
        return array_filter(get_object_vars($this));
    }
}
