<?php

declare(strict_types=1);

final class Child extends Base implements Countable, Marked
{
    use Helps;
    public function count(): int { return 3; }
}
