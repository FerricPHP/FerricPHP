<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** Marked-up text to HTML, by regular expressions as such code is written. */
final class Formatter
{
    private array $kept = [];

    public function __construct(private array $options = [])
    {
        $this->options += ['wrap' => false, 'class' => null];
    }

    public static function links(string $html): string
    {
        $html = preg_replace_callback('~(?<!["\'=>])\bhttps?://[^\s<>"]+[^\s<>".,;]~i', static function (array $m): string {
            $host = parse_url(html_entity_decode($m[0]), PHP_URL_HOST);
            return sprintf('<a href="%s" rel="%s">%s</a>', $m[0], $host === 'example.org' ? 'me' : 'nofollow', strlen($m[0]) > 30 ? substr($m[0], 0, 30) . '&hellip;' : $m[0]);
        }, $html);
        return preg_replace('/\b([\w.+-]+)@([\w-]+\.[\w.-]*\w)\b/', '<a href="mailto:$1@$2">$1 at $2</a>', $html);
    }

    public static function quotes(string $html): string
    {
        $parts = preg_split('/(<[^>]*>)/', $html, -1, PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_NO_EMPTY);
        $code = false;
        foreach ($parts as &$part) {
            if ($part[0] === '<') {
                $code = str_starts_with($part, '<code') ? true : ($part === '</code>' ? false : $code);
                continue;
            }
            if ($code || strpbrk($part, "'\"-.") === false) {
                continue;
            }
            $part = str_replace(['--', '...'], ['&ndash;', '&hellip;'], $part);
            $part = preg_replace(['/(^|[\s(\[])&quot;/', '/&quot;/', '/(\w)&#0?39;(\w)/', "/'(?=\w)/", "/'/"], ['$1&ldquo;', '&rdquo;', '$1&rsquo;$2', '&lsquo;', '&rsquo;'], $part);
        }
        unset($part);
        return implode('', $parts);
    }

    public function paragraphs(string $text): string
    {
        $text = str_replace(["\r\n", "\r"], "\n", $text);
        $text = preg_replace_callback('/`([^`\n]+)`/', fn (array $m): string => $this->keep('<code>' . e($m[1]) . '</code>'), $text);
        $text = preg_replace_callback('/\[(\w+)((?:\s+\w+=(?:"[^"]*"|\S+?))*)\](.*?)\[\/\1\]/s', $this->tag(...), $text);
        $html = [];
        foreach (preg_split('/\n{2,}/', trim($text)) as $block) {
            $html[] = match (true) {
                preg_match('/^(#{1,6})\s+(.+)$/', $block, $m) === 1 => '<h' . strlen($m[1]) . ' id="' . slug($m[2]) . '">' . $this->inline($m[2]) . '</h' . strlen($m[1]) . '>',
                str_starts_with($block, '* ') => "<ul>\n" . implode("\n", array_map(fn (string $line): string => '<li>' . $this->inline(ltrim($line, '* ')) . '</li>', explode("\n", $block))) . "\n</ul>",
                $block[0] === '>' => '<blockquote>' . $this->inline(preg_replace('/^>\s?/m', '', $block)) . '</blockquote>',
                default => '<p>' . nl2br($this->inline($block), false) . '</p>',
            };
        }
        $result = implode("\n", $html);
        return $this->kept ? strtr($result, $this->kept) : $result;
    }

    private function inline(string $text): string
    {
        $text = e($text);
        $text = preg_replace(['/\*\*(?=\S)(.+?)(?<=\S)\*\*/s', '/(?<!\w)_(?=\S)(.+?)(?<=\S)_(?!\w)/s'], ['<strong>$1</strong>', '<em>$1</em>'], $text);
        return preg_replace('/&amp;(#?\w+;)/', '&$1', $text);
    }

    private function tag(array $m): string
    {
        [, $name, $given, $inner] = $m;
        $attributes = [];
        if (preg_match_all('/(\w+)=(?:"([^"]*)"|(\S+))/', $given, $found, PREG_SET_ORDER)) {
            foreach ($found as $one) {
                $attributes[$one[1]] = $one[3] ?? $one[2];
            }
        }
        return $this->keep('<span' . attributes(['class' => $name] + $attributes) . '>' . e($inner) . '</span>');
    }

    private function keep(string $html): string
    {
        $key = "\x02" . count($this->kept) . "\x03";
        $this->kept[$key] = $html;
        return $key;
    }
}
