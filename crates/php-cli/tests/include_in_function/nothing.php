<?php
// Declares, and has no variable of its own.
if (!class_exists('Loaded', false)) { class Loaded { const N = 1; } }
return Loaded::N;
