<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Item
{
    public $id;
    public $name;
    public $price;
    public $note;

    public function __construct(private string $how = 'new')
    {
    }

    public function label(): string
    {
        return "$this->name ($this->price, $this->how)" . ($this->note === null ? '' : '*');
    }
}
