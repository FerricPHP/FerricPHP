<?php
trait Helps
{
    public function t() { static $n = 0; return __CLASS__ . ++$n; }
}
