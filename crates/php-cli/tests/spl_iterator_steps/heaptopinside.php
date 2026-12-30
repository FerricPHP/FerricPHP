<?php // The top a compare() sees while the elements are ordered anew.
class H extends SplMinHeap
{
    public bool $says = false;
    protected function compare($a, $b): int
    {
        if ($this->says) echo '[', json_encode($this->top()), ' ', count($this), '] ';
        return parent::compare($a, $b);
    }
}
class Q extends SplPriorityQueue
{
    public bool $says = false;
    public function compare($a, $b): int
    {
        if ($this->says) echo '[', json_encode($this->top()), ' ', count($this), '] ';
        return parent::compare($a, $b);
    }
}
$h = new H;
$q = new Q;
foreach ([5, 1, 4, 2, 3, 7, 6] as $n) {
    $h->insert($n);
    $q->insert("v$n", $n);
}
$h->says = $q->says = true;
while (count($h)) echo json_encode($h->extract()), "\n";
foreach ([Q::EXTR_DATA, Q::EXTR_BOTH] as $flags) {
    $q->setExtractFlags($flags);
    for ($i = 0; $i < 3; $i++) echo json_encode($q->extract()), "\n";
}
