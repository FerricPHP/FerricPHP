<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use DateTimeImmutable;
use JsonSerializable;
use Stringable;

final class Article implements JsonSerializable, Stringable
{
    use HasExtra;

    public ?Author $author = null;

    public function __construct(
        public readonly int $id,
        public string $title,
        public string $text,
        public readonly DateTimeImmutable $written,
        public array $tags = [],
        public State $state = State::Draft,
    ) {
    }

    /** Written again only when the title changes. */
    public string $slug {
        get => $this->made ??= slug($this->title) . '-' . $this->id;
    }
    private ?string $made = null;

    public static function fromRow(array $row): static
    {
        ['id' => $id, 'title' => $title, 'text' => $text, 'written' => $written] = $row;
        $article = new static((int) $id, $title, $text, new DateTimeImmutable($written), explode(',', $row['tags'] ?? ''), State::tryFrom((int) ($row['state'] ?? 0)) ?? State::Draft);
        foreach (array_diff_key($row, ['id' => 1, 'title' => 1, 'text' => 1, 'written' => 1, 'tags' => 1, 'state' => 1]) as $name => $value) {
            $article->$name = $value;
        }
        return $article;
    }

    public function isNew(): bool
    {
        return $this->written > new DateTimeImmutable('2026-06-01') && $this->state->isPublic();
    }

    public function words(): int
    {
        return str_word_count(strip_tags($this->text));
    }

    public function summary(int $words): string
    {
        $parts = preg_split('/\s+/u', strip_tags($this->text), $words + 1, PREG_SPLIT_NO_EMPTY);
        return count($parts) > $words ? implode(' ', array_slice($parts, 0, $words)) . '…' : implode(' ', $parts);
    }

    public function jsonSerialize(): array
    {
        return ['id' => $this->id, 'title' => $this->title, 'slug' => $this->slug, 'written' => $this->written->format('c'), 'tags' => $this->tags, 'state' => $this->state, 'author' => $this->author] + $this->extra;
    }

    public function __toString(): string
    {
        return "#{$this->id} {$this->title}";
    }
}
