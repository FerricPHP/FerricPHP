<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train\Shapes;

trait Tags
{
    private array $tags = ['new'];

    public function tag(string $tag): static
    {
        $this->tags[] = $tag;
        return $this;
    }

    public function tags(): array
    {
        return $this->tags;
    }
}
