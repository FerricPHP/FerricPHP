<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use Closure;
use ReflectionClass;
use ReflectionNamedType;

/** Makes objects with what their constructors ask for. */
final class Container
{
    /** @var array<string, object> */
    private array $made = [];
    /** @var array<string, Closure> */
    private array $makers = [];

    public function set(string $name, object $maker): static
    {
        if ($maker instanceof Closure) {
            $this->makers[$name] = $maker;
            unset($this->made[$name]);
        } else {
            $this->made[$name] = $maker;
        }
        return $this;
    }

    public function has(string $name): bool
    {
        return isset($this->made[$name]) || isset($this->makers[$name]) || class_exists($name);
    }

    public function get(string $name): object
    {
        return $this->made[$name] ??= isset($this->makers[$name]) ? $this->makers[$name]($this) : $this->make($name);
    }

    private function make(string $class): object
    {
        if (!class_exists($class)) {
            throw new NotFound("No class $class");
        }
        $reflection = new ReflectionClass($class);
        $constructor = $reflection->getConstructor();
        if ($constructor === null || $constructor->getNumberOfParameters() === 0) {
            return new $class();
        }
        $arguments = [];
        foreach ($constructor->getParameters() as $parameter) {
            $type = $parameter->getType();
            $arguments[$parameter->getName()] = match (true) {
                $type instanceof ReflectionNamedType && !$type->isBuiltin() => $this->get($type->getName()),
                $parameter->isDefaultValueAvailable() => $parameter->getDefaultValue(),
                default => null,
            };
        }
        return $reflection->newInstanceArgs($arguments);
    }
}
