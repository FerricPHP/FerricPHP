<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use DateInterval;
use DatePeriod;
use DateTime;
use DateTimeImmutable;
use DateTimeZone;

final class Reports
{
    public static function show(Request $request): Response
    {
        $rows = self::sales();
        $by = $request->input('by', 'month');
        $groups = [];
        foreach ($rows as $row) {
            $date = new DateTimeImmutable($row['day']);
            $key = $by === 'year' ? $date->format('Y') : $date->format('Y-m');
            $groups[$key]['count'] = ($groups[$key]['count'] ?? 0) + 1;
            $groups[$key]['sum'] ??= 0.0;
            $groups[$key]['sum'] += $row['price'] * $row['amount'];
            $groups[$key]['regions'][$row['region']] ??= 0;
            $groups[$key]['regions'][$row['region']] += $row['amount'];
        }
        ksort($groups);
        foreach ($groups as $key => &$group) {
            arsort($group['regions']);
            $group['best'] = array_key_first($group['regions']);
            $group['mean'] = round($group['sum'] / $group['count'], 2);
        }
        unset($group);
        usort($rows, compare_by('region', '-price', 'day'));
        array_multisort(array_column($rows, 'amount'), SORT_DESC, SORT_NUMERIC, array_column($rows, 'region'), SORT_ASC, $rows);
        $text = '';
        foreach (array_slice($rows, 0, 20) as ['region' => $region, 'price' => $price, 'day' => $day, 'amount' => $amount]) {
            $text .= sprintf("%-10s|%8.2f|%'.5d|%s\n", $region, $price, $amount, date('D, d M Y', strtotime($day)));
        }
        $total = array_sum(array_column($groups, 'sum'));
        $lines = [$text, 'total ' . number_format($total, 2, '.', "'"), 'largest ' . max(array_map(fn (array $g): float => $g['sum'], $groups))];
        return new Response('<pre>' . e(implode("\n", $lines) . "\n" . self::dates() . json_encode($groups, JSON_PRETTY_PRINT)) . '</pre>');
    }

    private static function sales(): array
    {
        $rows = [];
        foreach (range(0, 119) as $i) {
            $rows[] = ['region' => ['north', 'East', 'south', 'West'][$i % 4], 'day' => date('Y-m-d', 1767225600 + 86400 * 5 * $i), 'price' => ($i * 7919 % 9973) / 100, 'amount' => $i * 31 % 17 + 1];
        }
        return $rows;
    }

    private static function dates(): string
    {
        $zurich = new DateTimeZone('Europe/Zurich');
        $start = new DateTime('2026-03-28 10:00', $zurich);
        $out = [];
        foreach (new DatePeriod($start, new DateInterval('P1W'), 4) as $day) {
            $out[] = $day->format('l jS F Y H:i T') . ' ' . $day->setTimezone(new DateTimeZone('UTC'))->format('H:i');
        }
        $end = (clone $start)->modify('+3 months last day of this month midnight');
        $difference = $start->diff($end);
        $out[] = $difference->format('%R %m months %d days %h hours') . ' ' . $difference->days;
        $out[] = DateTimeImmutable::createFromFormat('d.m.Y H:i', '24.12.2026 18:00', $zurich)->sub(new DateInterval('PT90M'))->format(DATE_RFC2822);
        $out[] = date('N jS z W t L B G:i', mktime(12, 30, 0, 2, 28, 2028)) . (checkdate(2, 30, 2026) ? ' yes' : ' no');
        foreach (['tomorrow', 'first monday of january 2027', '2026-05-01T12:00:00+02:00', '@86400', '-2 weeks'] as $when) {
            $time = strtotime($when, 1780000000);
            $out[] = $time === false ? 'never' : gmdate('c', $time);
        }
        return implode("\n", $out) . "\n";
    }
}
