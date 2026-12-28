<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** Templates are PHP files; a layout, blocks and parts come from output buffering. */
final class View
{
    private array $blocks = [];
    private ?string $layout = null;
    private array $shared = [];
    private static array $found = [];

    public function __construct(private readonly string $folder, private readonly Translator $translator, private readonly Events $events)
    {
    }

    public function share(string|array $name, mixed $value = null): void
    {
        $this->shared = (is_array($name) ? $name : [$name => $value]) + $this->shared;
    }

    public function render(string $template, array $data = []): string
    {
        $content = $this->part($template, $data);
        while ($this->layout !== null) {
            $layout = $this->layout;
            $this->layout = null;
            $this->blocks['content'] = $content;
            $content = $this->part($layout, $data);
        }
        return $content;
    }

    public function part(string $template, array $data = []): string
    {
        $file = self::$found[$template] ??= $this->locate($template);
        extract($this->shared, EXTR_SKIP);
        extract($data, EXTR_OVERWRITE);
        ob_start();
        try {
            include $file;
            return (string) ob_get_contents();
        } finally {
            ob_end_clean();
        }
    }

    private function locate(string $template): string
    {
        foreach (['.html.php', '.php'] as $suffix) {
            if (file_exists($file = $this->folder . DIRECTORY_SEPARATOR . $template . $suffix)) {
                return $file;
            }
        }
        throw new NotFound("No template $template");
    }

    private function extend(string $layout): void
    {
        $this->layout = $layout;
    }

    private function start(string $block): void
    {
        ob_start();
        $this->blocks[$block] ??= '';
        $this->blocks['_open'][] = $block;
    }

    private function stop(): void
    {
        $this->blocks[array_pop($this->blocks['_open'])] .= trim(ob_get_clean());
    }

    private function block(string $name, string $default = ''): string
    {
        return !empty($this->blocks[$name]) ? $this->blocks[$name] : $default;
    }

    private function t(string $key, mixed ...$replace): string
    {
        return e($this->translator->get($key, $replace));
    }

    private function title(string $title): string
    {
        return e($this->events->fire('title', $title));
    }

    /** One of the values in turn. */
    private function cycle(string ...$values): string
    {
        static $turn = 0;
        return $values[$turn++ % count($values)];
    }
}
