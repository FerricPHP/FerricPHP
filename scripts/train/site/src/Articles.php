<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use DateInterval;
use DateTimeImmutable;
use Generator;

/** The articles: made once, kept serialized in a file. */
final class Articles
{
    private const WORDS = ['river', 'stone', 'light', 'window', 'garden', 'letter', 'morning', 'journey', 'silver', 'harbour', 'quiet', 'market', 'bridge', 'winter', 'paper', 'song'];
    private ?array $articles = null;

    /** @return list<Article> */
    public function all(): array
    {
        if ($this->articles !== null) {
            return $this->articles;
        }
        $file = TRAIN_WORK . '/articles.cache';
        if (is_readable($file) && ($text = file_get_contents($file)) !== false) {
            $data = unserialize($text, ['allowed_classes' => [Article::class, Author::class, State::class, DateTimeImmutable::class]]);
            if (is_array($data) && isset($data['articles'])) {
                return $this->articles = $data['articles'];
            }
        }
        $this->articles = iterator_to_array($this->write(60), false);
        file_put_contents($file . getmypid(), serialize(['made' => time(), 'articles' => $this->articles]), LOCK_EX);
        rename($file . getmypid(), $file);
        return $this->articles;
    }

    private function write(int $count): Generator
    {
        $authors = [new Author(1, 'Ada Morgan', 'ada@example.org'), new Author(2, "Finn O'Leary"), new Author(3, 'Zoë Müller', 'zoe@example.org')];
        $day = new DateTimeImmutable('2026-01-05 09:30:00');
        for ($i = 1; $i <= $count; $i++) {
            $words = self::WORDS;
            $title = ucwords($words[$i % 16] . ' ' . $words[($i * 7) % 16] . ' ' . $words[($i * 5 + 3) % 16]);
            $article = new Article($i, $title, $this->text($i), $day, array_slice($words, $i % 12, 3), State::from($i % 3));
            $article->author = $i % 11 === 0 ? null : $authors[$i % 3];
            $article->rating = ($i * 37) % 50 / 10;
            yield $title => $article;
            $day = $day->add(new DateInterval('P' . ($i % 9 + 1) . 'DT' . $i . 'M'));
        }
        return $count;
    }

    private function text(int $seed): string
    {
        $text = "# About number $seed\n\n";
        for ($p = 0; $p < 4; $p++) {
            $line = [];
            for ($w = 0; $w < 40; $w++) {
                $word = self::WORDS[($seed * 31 + $p * 17 + $w * $w) % 16];
                $line[] = match ($w % 13) { 0 => ucfirst($word), 5 => "**$word**", 7 => "_{$word}_", 9 => "\"$word\"", 11 => "`$word<$w>`", default => $word };
            }
            $text .= implode(' ', $line) . ".\nSee https://example.org/$seed?a=1&b=$p or write to someone@example.org.\n\n";
        }
        return $text . "* one\n* two -- or more...\n* three\n\n> It is 'quoted' text.\n\n[tag name=\"value\" size=3]inner[/tag]\n";
    }

    public function find(string $slug): Article
    {
        foreach ($this->all() as $article) {
            if ($article->slug === $slug) {
                return $article;
            }
        }
        throw new NotFound("No article $slug");
    }

    /** @return array{list<Article>, int} */
    public function page(int $page, int $size, string $sort = 'written', ?string $tag = null): array
    {
        $articles = array_values(array_filter($this->all(), fn (Article $a): bool => $a->state !== State::Hidden && ($tag === null || in_array($tag, $a->tags, true))));
        usort($articles, match ($sort) {
            'title' => static fn (Article $a, Article $b): int => strnatcasecmp($a->title, $b->title),
            'author' => static fn (Article $a, Article $b): int => strcmp($a->author->name ?? '', $b->author->name ?? '') ?: $a->id <=> $b->id,
            'words' => static fn (Article $a, Article $b): int => $b->words() <=> $a->words(),
            default => static fn (Article $a, Article $b): int => $b->written <=> $a->written,
        });
        return [array_slice($articles, ($page - 1) * $size, $size), (int) ceil(count($articles) / $size)];
    }

    /** @return array<string, int> */
    public function tags(): array
    {
        $tags = array_count_values(array_merge(...array_map(static fn (Article $a): array => $a->tags, $this->all())));
        arsort($tags);
        return array_slice($tags, 0, 8, true);
    }
}
