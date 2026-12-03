#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""A keep-alive load generator for HTTP/1.1 and HTTP/2 (cleartext), stdlib only.

wrk, oha and h2load are not installed here, `ab` speaks HTTP/1.0 and python's
`h2` is not installed, so this is a small closed-loop client on asyncio:

- `--proto h1`: `-c` keep-alive HTTP/1.1 connections, one request in flight on
  each. A server that closes after a response (`Connection: close`, as
  `php -S` does) is reconnected to and the reconnects are counted.
- `--proto h2`: HTTP/2 with prior knowledge (h2c): `-c` connections, each with
  `--streams` requests multiplexed. It speaks just enough HTTP/2 (HPACK
  encoding without Huffman or table updates, flow control windows opened wide,
  response headers not decoded beyond `:status`) to keep the load honest.

It reports requests/s, latency percentiles (request sent to last response
byte) and, given `--pid`s, the server's CPU time per request from
`/proc/<pid>/stat` deltas over the measured window (the pids and their
descendants, threads included). The window starts after `--warmup` seconds, so
the connections are up and the server warm. `--procs` splits the connections
over that many load generator processes; the generator's own CPU use is
reported so a generator-bound run is recognisable (use more `--procs`, or
give it more CPUs).

    loadgen.py http://127.0.0.1:8080/hello.php --proto h2 -c 4 --streams 8 \\
        -s 5 --pid 1234
"""

import argparse
import array
import asyncio
import json
import multiprocessing
import os
import re
import resource
import struct
import sys
import time
import urllib.parse
from collections import Counter

CLK_TCK = os.sysconf("SC_CLK_TCK")


# ---------------------------------------------------------------- /proc CPU


def descendants(pid):
    """`pid` and every process below it (a snapshot from /proc)."""
    parent = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat", encoding="ascii") as f:
                parent[int(entry)] = int(f.read().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            pass
    found, todo = [], [pid]
    while todo:
        p = todo.pop()
        if p in parent or p == pid:
            found.append(p)
        todo.extend(c for c, pp in parent.items() if pp == p and c not in found and c != p)
    return found


def cpu_seconds(pids):
    """User plus system time so far of `pids`, all their threads (exited
    children of a process are not counted: they are not part of the server)."""
    total = 0
    for pid in pids:
        try:
            with open(f"/proc/{pid}/stat", encoding="ascii") as f:
                fields = f.read().rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])
        except (OSError, IndexError, ValueError):
            pass
    return total / CLK_TCK


# ------------------------------------------------------------------ stats


class Stats:
    def __init__(self, start, end):
        self.start, self.end = start, end
        self.lat = array.array("d")
        self.bytes = 0
        self.status = Counter()
        self.errors = 0
        self.reconnects = 0
        self.alive = 0

    def done(self, t0, now, status, nbytes):
        self.status[status] += 1
        if self.start <= now <= self.end:
            self.lat.append(now - t0)
            self.bytes += nbytes


# ------------------------------------------------------------------ HTTP/1


_HEAD_END = b"\r\n\r\n"
_CL = re.compile(rb"\r\ncontent-length:[ \t]*(\d+)", re.I)
_CLOSE = re.compile(rb"\r\nconnection:[ \t]*close", re.I)
_CHUNKED = re.compile(rb"\r\ntransfer-encoding:[ \t]*[^\r]*chunked", re.I)


class H1(asyncio.Protocol):
    """One keep-alive connection, one request in flight."""

    def __init__(self, loop, target, stats, finished):
        self.loop, self.target, self.stats, self.finished = loop, target, stats, finished
        self.transport = None
        self.buf = bytearray()
        self.state = "head"  # head | length | chunked | eof
        self.left = 0
        self.chunk_state = None
        self.t0 = 0.0
        self.status = 0
        self.size = 0
        self.close_after = False

    def connect(self):
        t = self.loop.create_task(self._connect())
        t.add_done_callback(lambda _t: None)

    async def _connect(self):
        try:
            await self.loop.create_connection(lambda: self, self.target.host, self.target.port)
        except OSError:
            self.stats.errors += 1
            if time.monotonic() < self.stats.end:
                await asyncio.sleep(0.05)
                self.connect()
            else:
                self.finished()

    def connection_made(self, transport):
        self.transport = transport
        self.stats.alive += 1
        self.send()

    def connection_lost(self, exc):
        self.stats.alive -= 1
        if self.state == "eof" and self.t0:
            self._complete()  # a body ended by the close
        elif self.t0:
            self.stats.errors += 1  # lost mid-request
        self.t0 = 0.0
        if time.monotonic() < self.stats.end:
            self.stats.reconnects += 1
            self.connect()
        else:
            self.finished()

    def send(self):
        self.buf.clear()
        self.state = "head"
        self.size = 0
        self.t0 = time.monotonic()
        self.transport.write(self.target.h1_request)

    def data_received(self, data):
        while data:
            if self.state == "head":
                self.buf += data
                end = self.buf.find(_HEAD_END)
                if end < 0:
                    return
                head = bytes(self.buf[: end + 2])
                data = bytes(self.buf[end + 4 :])
                self.buf.clear()
                self.status = int(head[9:12])
                self.close_after = bool(_CLOSE.search(head)) or head.startswith(b"HTTP/1.0")
                m = _CL.search(head)
                if _CHUNKED.search(head):
                    self.state, self.chunk_state = "chunked", ("size", 0)
                elif m:
                    self.state, self.left = "length", int(m.group(1))
                elif self.status in (204, 304) or 100 <= self.status < 200:
                    self.state, self.left = "length", 0
                else:
                    self.state = "eof"
                if self.state == "length" and self.left == 0:
                    self._complete()
                    return
            elif self.state == "length":
                take = min(self.left, len(data))
                self.left -= take
                self.size += take
                data = data[take:]
                if self.left == 0:
                    self._complete()
                    if data:
                        self.stats.errors += 1  # more than the length said
                    return
            elif self.state == "chunked":
                data = self._chunked(data)
                if data is None:
                    return
            else:  # eof
                self.size += len(data)
                return

    def _chunked(self, data):
        """Consumes chunk framing; None when the response ended or more input is needed."""
        self.buf += data
        while True:
            kind, n = self.chunk_state
            if kind == "size":
                end = self.buf.find(b"\r\n")
                if end < 0:
                    return None
                n = int(bytes(self.buf[:end]).split(b";")[0], 16)
                del self.buf[: end + 2]
                self.chunk_state = ("data", n) if n else ("trailer", 0)
            elif kind == "data":
                take = min(n, len(self.buf))
                del self.buf[:take]
                self.size += take
                n -= take
                if n:
                    self.chunk_state = ("data", n)
                    return None
                self.chunk_state = ("crlf", 0)
            elif kind == "crlf":
                if len(self.buf) < 2:
                    return None
                del self.buf[:2]
                self.chunk_state = ("size", 0)
            else:  # trailer: up to the empty line
                end = self.buf.find(b"\r\n")
                if end < 0:
                    return None
                del self.buf[: end + 2]
                if end == 0:
                    self.buf.clear()
                    self._complete()
                    return None

    def _complete(self):
        now = time.monotonic()
        self.stats.done(self.t0, now, self.status, self.size)
        self.t0 = 0.0
        if self.close_after or self.state == "eof":
            self.transport.close()
        elif now >= self.stats.end:
            self.transport.close()
        else:
            self.send()


# ------------------------------------------------------------------ HTTP/2

_PREFACE = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
_HUGE = (1 << 31) - 1
_STATIC_STATUS = {0x88: 200, 0x89: 204, 0x8A: 206, 0x8B: 304, 0x8C: 400, 0x8D: 404, 0x8E: 500}


def _frame(kind, flags, stream, payload=b""):
    return struct.pack(">I", len(payload))[1:] + bytes((kind, flags)) + struct.pack(">I", stream) + payload


def _hpack_int(value, prefix_bits, first):
    """HPACK integer (RFC 7541 §5.1) with `first` the bits above the prefix."""
    limit = (1 << prefix_bits) - 1
    if value < limit:
        return bytes((first | value,))
    out = bytearray((first | limit,))
    value -= limit
    while value >= 128:
        out.append(value % 128 + 128)
        value //= 128
    out.append(value)
    return bytes(out)


def _hpack_str(s):
    b = s.encode("latin-1")
    return _hpack_int(len(b), 7, 0) + b


def hpack_request(method, path, authority, headers):
    """A request header block that needs no dynamic table: indexed names for
    the pseudo headers, literal (never indexed) fields for the rest."""
    out = bytearray()
    out += b"\x82" if method == "GET" else b"\x83"
    out += b"\x86"  # :scheme http
    out += b"\x84" if path == "/" else _hpack_int(4, 4, 0) + _hpack_str(path)
    out += _hpack_int(1, 4, 0) + _hpack_str(authority)
    for k, v in headers:
        out += b"\x00" + _hpack_str(k.lower()) + _hpack_str(v)
    return bytes(out)


class H2(asyncio.Protocol):
    """One h2c connection with up to `streams` requests in flight."""

    def __init__(self, loop, target, stats, finished, streams):
        self.loop, self.target, self.stats, self.finished = loop, target, stats, finished
        self.want = streams
        self.transport = None
        self.buf = bytearray()
        self.next_id = 1
        self.open = {}  # stream id -> [t0, status, bytes]
        self.cap = 100  # until the server's SETTINGS says
        self.consumed = 0
        self.skip = 0  # bytes of a DATA frame still to come
        self.skip_end = None  # stream that ends with that frame
        self.skip_stream = 0
        self.dead = False
        self.block = hpack_request("GET", target.path, target.authority, target.headers)

    def connect(self):
        t = self.loop.create_task(self._connect())
        t.add_done_callback(lambda _t: None)

    async def _connect(self):
        try:
            await self.loop.create_connection(lambda: self, self.target.host, self.target.port)
        except OSError:
            self.stats.errors += 1
            if time.monotonic() < self.stats.end:
                await asyncio.sleep(0.05)
                self.connect()
            else:
                self.finished()

    def connection_made(self, transport):
        self.transport = transport
        self.stats.alive += 1
        self.buf.clear()
        self.next_id, self.open, self.dead = 1, {}, False
        settings = struct.pack(">HIHIHIHI", 2, 0, 3, 0, 4, 1 << 30, 5, 1 << 20)
        transport.write(
            _PREFACE
            + _frame(4, 0, 0, settings)
            + _frame(8, 0, 0, struct.pack(">I", _HUGE - 65535))
        )
        self.fill()

    def connection_lost(self, exc):
        self.stats.alive -= 1
        if self.open:
            self.stats.errors += len(self.open)
        self.open = {}
        if time.monotonic() < self.stats.end:
            self.stats.reconnects += 1
            self.connect()
        else:
            self.finished()

    def fill(self):
        if self.dead or time.monotonic() >= self.stats.end:
            if not self.open:
                self.transport.close()
            return
        out = []
        while len(self.open) < min(self.want, self.cap):
            sid = self.next_id
            self.next_id += 2
            self.open[sid] = [time.monotonic(), 0, 0]
            out.append(_frame(1, 0x5, sid, self.block))
            if self.next_id > 0x7FFFFFF0:  # ids are exhausted: end this connection
                self.dead = True
                break
        if out:
            self.transport.write(b"".join(out))

    def _finish(self, sid, ok=True):
        st = self.open.pop(sid, None)
        if st is None:
            return
        if ok:
            self.stats.done(st[0], time.monotonic(), st[1], st[2])
        else:
            self.stats.errors += 1

    def data_received(self, data):
        buf = self.buf
        if self.skip:
            take = min(self.skip, len(data))
            self.skip -= take
            self.open.get(self.skip_stream, [0, 0, 0])[2] += take
            data = data[take:]
            if not self.skip:
                if self.skip_end is not None:
                    self._finish(self.skip_end)
                    self.skip_end = None
                self.fill()
            if not data:
                return
        buf += data
        pos, n = 0, len(buf)
        while n - pos >= 9:
            length = int.from_bytes(buf[pos : pos + 3], "big")
            kind, flags = buf[pos + 3], buf[pos + 4]
            sid = int.from_bytes(buf[pos + 5 : pos + 9], "big") & 0x7FFFFFFF
            if kind == 0 and not flags & 0x8:  # DATA, unpadded: stream through it
                have = min(length, n - pos - 9)
                st = self.open.get(sid)
                if st is not None:
                    st[2] += have
                self.consumed += length
                pos += 9 + have
                if have < length:
                    self.skip = length - have
                    self.skip_stream = sid
                    self.skip_end = sid if flags & 1 else None
                    break
                if flags & 1:
                    self._finish(sid)
                continue
            if n - pos - 9 < length:
                break
            payload = bytes(buf[pos + 9 : pos + 9 + length])
            pos += 9 + length
            if kind == 0:  # padded DATA
                pad = payload[0]
                st = self.open.get(sid)
                if st is not None:
                    st[2] += length - 1 - pad
                self.consumed += length
                if flags & 1:
                    self._finish(sid)
            elif kind == 1:  # HEADERS
                if flags & 0x8:
                    payload = payload[1 : len(payload) - payload[0]]
                if flags & 0x20:
                    payload = payload[5:]
                st = self.open.get(sid)
                if st is not None and payload and not st[1]:
                    st[1] = _STATIC_STATUS.get(payload[0], -1)  # -1: a literal status
                if flags & 1:
                    self._finish(sid)
            elif kind == 4:  # SETTINGS
                if not flags & 1:
                    for i in range(0, len(payload) - 5, 6):
                        ident, val = struct.unpack(">HI", payload[i : i + 6])
                        if ident == 3:
                            self.cap = max(1, val)
                    self.transport.write(_frame(4, 1, 0))
            elif kind == 6 and not flags & 1:  # PING
                self.transport.write(_frame(6, 1, 0, payload))
            elif kind == 7:  # GOAWAY
                self.dead = True
            elif kind == 3:  # RST_STREAM
                self._finish(sid, ok=False)
        del buf[:pos]
        if self.consumed > 1 << 24:
            self.transport.write(_frame(8, 0, 0, struct.pack(">I", self.consumed)))
            self.consumed = 0
        if self.dead and not self.open:
            self.transport.close()
            return
        self.fill()


# ------------------------------------------------------------------ driver


class Target:
    def __init__(self, url, headers):
        u = urllib.parse.urlsplit(url)
        self.host = u.hostname or "127.0.0.1"
        self.port = u.port or 80
        self.path = (u.path or "/") + (f"?{u.query}" if u.query else "")
        self.authority = u.netloc
        self.headers = list(headers)
        head = [f"GET {self.path} HTTP/1.1", f"Host: {self.authority}", "User-Agent: loadgen"]
        head += [f"{k}: {v}" for k, v in self.headers]
        self.h1_request = ("\r\n".join(head) + "\r\n\r\n").encode("latin-1")


def _worker(conn, url, headers, proto, conns, streams, start, end):
    async def run():
        loop = asyncio.get_running_loop()
        stats = Stats(start, end)
        target = Target(url, headers)
        pending = [conns]
        fut = loop.create_future()

        def finished():
            pending[0] -= 1
            if pending[0] <= 0 and not fut.done():
                fut.set_result(None)

        for _ in range(conns):
            c = H1(loop, target, stats, finished) if proto == "h1" else H2(
                loop, target, stats, finished, streams)
            c.connect()
        try:
            await asyncio.wait_for(fut, max(0.1, end - time.monotonic()) + 30)
        except asyncio.TimeoutError:
            stats.errors += 1
        return stats

    stats = asyncio.run(run())
    conn.send(
        {
            "lat": stats.lat.tobytes(),
            "bytes": stats.bytes,
            "status": dict(stats.status),
            "errors": stats.errors,
            "reconnects": stats.reconnects,
        }
    )
    conn.close()


def percentile(sorted_lat, q):
    if not sorted_lat:
        return 0.0
    return sorted_lat[min(len(sorted_lat) - 1, int(q * len(sorted_lat)))]


def run_load(url, proto="h1", conns=8, streams=1, seconds=5.0, warmup=0.5, procs=1,
             headers=(), pids=()):
    """One measured run. `pids` are root pids of the server (their descendants
    are included, re-read at both ends of the window). Returns a dict:
    rps, n, p50/p90/p99/p999/max_ms, mbps, status {code: n}, errors,
    reconnects, cpu_us_per_req (None without pids), lg_cpu (load generator
    cores busy), wall."""
    procs = max(1, min(procs, conns))
    ctx = multiprocessing.get_context("fork")
    start = time.monotonic() + 0.3 + warmup
    end = start + seconds
    shares = [conns // procs + (1 if i < conns % procs else 0) for i in range(procs)]
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    workers = []
    for share in shares:
        parent, child = ctx.Pipe(duplex=False)
        p = ctx.Process(target=_worker, args=(child, url, list(headers), proto, share, streams,
                                              start, end))
        p.start()
        child.close()
        workers.append((p, parent))

    def at(t):
        d = t - time.monotonic()
        if d > 0:
            time.sleep(d)

    at(start)
    groups = [p for root in pids for p in descendants(root)]
    cpu0 = cpu_seconds(groups)
    at(end)
    groups_end = [p for root in pids for p in descendants(root)]
    cpu1 = cpu_seconds(sorted(set(groups) | set(groups_end)))
    lat = array.array("d")
    nbytes, errors, reconnects, status = 0, 0, 0, Counter()
    for p, pipe in workers:
        try:
            r = pipe.recv()
        except EOFError:
            errors += 1
            r = None
        if r:
            a = array.array("d")
            a.frombytes(r["lat"])
            lat.extend(a)
            nbytes += r["bytes"]
            errors += r["errors"]
            reconnects += r["reconnects"]
            status.update({int(k): v for k, v in r["status"].items()})
        p.join()
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    lg = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    s = sorted(lat)
    n = len(s)
    out = {
        "n": n,
        "rps": n / seconds,
        "p50_ms": percentile(s, 0.50) * 1e3,
        "p90_ms": percentile(s, 0.90) * 1e3,
        "p99_ms": percentile(s, 0.99) * 1e3,
        "p999_ms": percentile(s, 0.999) * 1e3,
        "max_ms": (s[-1] * 1e3) if s else 0.0,
        "mbps": nbytes / seconds / 1e6,
        "status": dict(status),
        "errors": errors,
        "reconnects": reconnects,
        "cpu_us_per_req": (max(0.0, cpu1 - cpu0) * 1e6 / n) if pids and n else None,
        "lg_cpu": lg / (seconds + warmup + 0.3),
        "procs": procs,
    }
    return out


def non_ok(status):
    """Responses that are not 2xx/3xx (an unrecognised h2 literal status is -1 and counts as ok)."""
    return sum(v for k, v in status.items() if k >= 400)


def format_result(r):
    lines = [
        f"requests      {r['n']}  ({r['rps']:.0f}/s)",
        f"latency ms    p50 {r['p50_ms']:.3f}  p90 {r['p90_ms']:.3f}  p99 {r['p99_ms']:.3f}  "
        f"p99.9 {r['p999_ms']:.3f}  max {r['max_ms']:.3f}",
        f"throughput    {r['mbps']:.1f} MB/s",
        f"status        {dict(sorted(r['status'].items()))}  errors {r['errors']}  "
        f"reconnects {r['reconnects']}",
        f"load gen CPU  {r['lg_cpu']:.2f} cores over {r['procs']} process(es)",
    ]
    if r["cpu_us_per_req"] is not None:
        lines.append(f"server CPU    {r['cpu_us_per_req']:.1f} us/request")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("url")
    ap.add_argument("--proto", choices=("h1", "h2"), default="h1")
    ap.add_argument("-c", "--conns", type=int, default=8)
    ap.add_argument("--streams", type=int, default=1, help="requests in flight per h2 connection")
    ap.add_argument("-s", "--seconds", type=float, default=5)
    ap.add_argument("-w", "--warmup", type=float, default=0.5)
    ap.add_argument("--procs", type=int, default=1, help="load generator processes")
    ap.add_argument("-H", "--header", action="append", default=[], help="'Name: value'")
    ap.add_argument("--pid", type=int, action="append", default=[],
                    help="server pid whose CPU (and descendants') is counted; repeatable")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()
    headers = []
    for h in a.header:
        name, _, value = h.partition(":")
        headers.append((name.strip(), value.strip()))
    r = run_load(a.url, a.proto, a.conns, a.streams, a.seconds, a.warmup, a.procs, headers, a.pid)
    print(json.dumps(r) if a.json else format_result(r))
    return 1 if r["n"] == 0 else 0


if __name__ == "__main__":
    sys.exit(main())
