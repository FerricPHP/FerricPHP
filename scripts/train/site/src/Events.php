<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** Listeners by name and priority; what one returns goes on to the next. */
final class Events
{
    private array $listeners = [];
    private array $sorted = [];
    private static int $fired = 0;
    private array $running = [];

    public function listen(string $event, callable|string|array $listener, int $priority = 10): static
    {
        $this->listeners[$event][$priority][] = $listener;
        unset($this->sorted[$event]);
        return $this;
    }

    public function forget(string $event, callable|string|array $listener): bool
    {
        foreach ($this->listeners[$event] ?? [] as $priority => $listeners) {
            foreach ($listeners as $i => $one) {
                if ($one === $listener) {
                    unset($this->listeners[$event][$priority][$i], $this->sorted[$event]);
                    if (empty($this->listeners[$event][$priority])) {
                        unset($this->listeners[$event][$priority]);
                    }
                    return true;
                }
            }
        }
        return false;
    }

    public function has(string $event): bool
    {
        return !empty($this->listeners[$event]);
    }

    public function fire(string $event, mixed $value = null, mixed ...$more): mixed
    {
        self::$fired++;
        if (!isset($this->listeners[$event])) {
            return $value;
        }
        if (!isset($this->sorted[$event])) {
            ksort($this->listeners[$event]);
            $this->sorted[$event] = array_merge(...$this->listeners[$event]);
        }
        $this->running[] = $event;
        foreach ($this->sorted[$event] as $listener) {
            $result = $more ? call_user_func_array($listener, [$value, ...$more]) : call_user_func($listener, $value);
            if ($result !== null) {
                $value = $result;
            }
        }
        array_pop($this->running);
        return $value;
    }

    public static function count(): int
    {
        return self::$fired;
    }
}
