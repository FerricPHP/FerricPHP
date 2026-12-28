<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

enum State: int
{
    case Draft = 0;
    case Shown = 1;
    case Hidden = 2;

    public const DEFAULT = self::Draft;

    public function label(): string
    {
        return match ($this) {
            self::Draft => 'draft',
            self::Shown => 'shown',
            self::Hidden => 'hidden',
        };
    }

    public function isPublic(): bool
    {
        return $this === self::Shown;
    }

    public static function labels(): array
    {
        return array_column(array_map(static fn (self $s): array => [$s->name, $s->label()], self::cases()), 1, 0);
    }
}
