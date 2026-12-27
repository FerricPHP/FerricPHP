<?php
namespace Site\One;

function in_array($needle, $list, $strict = false)
{
    return 'mine ' . $needle . ' of ' . \count($list);
}

function count($list)
{
    return 'counted';
}
