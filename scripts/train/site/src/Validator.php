<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

final class Validator
{
    public function __construct(private readonly Translator $translator, private readonly array $rules)
    {
    }

    public function check(array &$values): array
    {
        $errors = [];
        foreach ($this->rules as $field => $rules) {
            $value = $values[$field] ?? null;
            foreach (is_string($rules) ? explode('|', $rules) : (is_array($rules) ? $rules : [$rules]) as $rule) {
                if (is_callable($rule) && !is_string($rule)) {
                    $error = $rule($value);
                } else {
                    [$name, $argument] = explode(':', $rule) + [1 => null];
                    $error = $this->{'check' . ucfirst($name)}($value, $argument) ? null : "errors.$name";
                }
                if ($error !== null) {
                    $errors[$field][] = $this->translator->get($error, ['field' => $field, 'min' => $argument ?? 0]);
                    break;
                }
            }
        }
        return $errors;
    }

    private function checkRequired(?string $value): bool
    {
        return $value !== null && $value !== '';
    }

    private function checkMin(?string $value, string $argument): bool
    {
        return mb_strlen($value ?? '') >= (int) $argument;
    }

    private function checkEmail(?string $value): bool
    {
        return filter_var($value, FILTER_VALIDATE_EMAIL) !== false;
    }
}
