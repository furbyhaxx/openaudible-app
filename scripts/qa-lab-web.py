#!/usr/bin/env python3
"""Same-origin front end for one QA run: serves a release bundle and proxies Audiobookshelf.

    qa-lab-web.py --run-id RUN --bundle DIR --listen-port PORT --upstream http://127.0.0.1:ABS

- Static files come from the bundle with the correct MIME types (notably `application/wasm`),
  `Cache-Control: no-store` and byte-range support.
- ABS routes (login, API, media, HLS, sockets, public sessions) go to the upstream container
  with method, path, query, body, `Range` and `Authorization` unchanged; responses stream back
  and a client abort closes the upstream request. `Upgrade` requests (socket.io WebSockets)
  become a raw tunnel.
- It binds 127.0.0.1 only. Logs never contain query values, tokens, session IDs or bodies.
- `/__qa/secure-context` is a tiny page that reports `window.isSecureContext`.
"""

from __future__ import annotations

import argparse
import http.client
import mimetypes
import re
import select
import socket
import sys
import threading
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

PROXY_PREFIXES = (
    "/api/", "/login", "/logout", "/status", "/init", "/auth/", "/socket.io/", "/hls/",
    "/public/", "/ping", "/healthcheck", "/feed/", "/s/", "/metadata/",
)
HOP_BY_HOP = {"connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailers",
              "transfer-encoding", "upgrade", "proxy-connection"}
EXTRA_TYPES = {
    ".wasm": "application/wasm", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css",
    ".html": "text/html; charset=utf-8", ".json": "application/json", ".webmanifest": "application/manifest+json",
    ".svg": "image/svg+xml", ".webp": "image/webp", ".png": "image/png", ".ico": "image/x-icon",
    ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf", ".txt": "text/plain; charset=utf-8",
    ".map": "application/json",
}
SECURE_PAGE = (
    b"<!doctype html><meta charset=utf-8><title>secure context</title><pre id=r></pre>"
    b"<script>document.getElementById('r').textContent="
    b"'isSecureContext='+window.isSecureContext+' origin='+location.origin</script>"
)
SESSION_SEGMENT = re.compile(r"(/session/)[^/]+")
TOKENISH_SEGMENT = re.compile(r"/eyJ[\w.-]{20,}")
CHUNK = 64 * 1024


class Config:
    """Immutable settings shared by every request handler."""

    bundle: Path
    upstream_host: str
    upstream_port: int
    coi: bool


def redact(path: str) -> str:
    """Return the request path for logs: query values and session or token segments removed."""
    parts = urlsplit(path)
    clean = TOKENISH_SEGMENT.sub("/<token>", SESSION_SEGMENT.sub(r"\1<id>", parts.path))
    keys = [pair.partition("=")[0] for pair in parts.query.split("&") if pair]
    return clean + ("?" + "&".join(f"{k}=…" for k in keys) if keys else "")


def is_proxied(path: str) -> bool:
    return path.startswith(PROXY_PREFIXES)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "qa-lab-web"
    cfg: Config

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - stdlib signature
        return

    def log_request(self, code: int | str = "-", size: int | str = "-") -> None:
        return

    def access(self, code: int | str, size: int | str) -> None:
        print(f"{self.command} {redact(self.path)} -> {code} {size}", flush=True)

    # -- dispatch ---------------------------------------------------------------------------

    def do_GET(self) -> None:
        self.route()

    do_POST = do_PUT = do_PATCH = do_DELETE = do_OPTIONS = do_GET

    def do_HEAD(self) -> None:
        self.route()

    def route(self) -> None:
        path = urlsplit(self.path).path
        if path == "/__qa/secure-context":
            self.send_bytes(200, SECURE_PAGE, "text/html; charset=utf-8")
        elif is_proxied(path):
            if self.headers.get("Upgrade", "").lower() == "websocket":
                self.tunnel()
            else:
                self.proxy()
        elif self.command in ("GET", "HEAD"):
            self.static(path)
        else:
            self.send_bytes(405, b"method not allowed", "text/plain")

    # -- static -----------------------------------------------------------------------------

    def extra_headers(self) -> None:
        self.send_header("Cache-Control", "no-store")
        if self.cfg.coi:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")

    def send_bytes(self, status: int, body: bytes, ctype: str) -> None:
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.extra_headers()
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)
        self.access(status, len(body))

    def resolve(self, path: str) -> Path | None:
        rel = Path(path.lstrip("/"))
        target = (self.cfg.bundle / rel).resolve()
        if not target.is_relative_to(self.cfg.bundle):
            return None
        if target.is_dir():
            target = target / "index.html"
        if target.is_file():
            return target
        # Navigations to unknown extension-less paths get the app shell; missing assets stay 404.
        if "." not in rel.name and "text/html" in self.headers.get("Accept", ""):
            shell = self.cfg.bundle / "index.html"
            return shell if shell.is_file() else None
        return None

    def static(self, path: str) -> None:
        file = self.resolve(path)
        if file is None:
            self.send_bytes(404, b"not found", "text/plain")
            return
        ctype = EXTRA_TYPES.get(file.suffix.lower()) or mimetypes.guess_type(file.name)[0] or "application/octet-stream"
        size = file.stat().st_size
        start, end, status = 0, size - 1, 200
        rng = self.headers.get("Range")
        if rng:
            match = re.fullmatch(r"bytes=(\d*)-(\d*)", rng.strip())
            if not match or (not match[1] and not match[2]):
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                self.access(416, 0)
                return
            if match[1]:
                start = int(match[1])
                end = min(int(match[2]), size - 1) if match[2] else size - 1
            else:
                start = max(size - int(match[2]), 0)
            if start >= size or start > end:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                self.access(416, 0)
                return
            status = 206
        length = end - start + 1
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(length))
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.extra_headers()
        self.end_headers()
        if self.command != "HEAD":
            with file.open("rb") as handle:
                handle.seek(start)
                left = length
                while left > 0:
                    block = handle.read(min(CHUNK, left))
                    if not block:
                        break
                    self.wfile.write(block)
                    left -= len(block)
        self.access(status, length)

    # -- proxy ------------------------------------------------------------------------------

    def forward_headers(self) -> dict[str, str]:
        headers = {k: v for k, v in self.headers.items() if k.lower() not in HOP_BY_HOP and k.lower() != "host"}
        headers["Host"] = self.headers.get("Host") or f"{self.cfg.upstream_host}:{self.cfg.upstream_port}"
        headers["Connection"] = "close"
        return headers

    def proxy(self) -> None:
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else None
        conn = http.client.HTTPConnection(self.cfg.upstream_host, self.cfg.upstream_port, timeout=300)
        try:
            conn.request(self.command, self.path, body=body, headers=self.forward_headers())
            resp = conn.getresponse()
        except OSError as error:
            conn.close()
            self.send_bytes(502, f"upstream unavailable: {type(error).__name__}".encode(), "text/plain")
            return
        origin = f"http://{self.cfg.upstream_host}:{self.cfg.upstream_port}"
        self.send_response(resp.status, resp.reason)
        sent_length = None
        for key, value in resp.getheaders():
            lower = key.lower()
            if lower in HOP_BY_HOP:
                continue
            if lower == "location" and value.startswith(origin):
                value = value[len(origin):] or "/"
            if lower == "content-length":
                sent_length = int(value)
            self.send_header(key, value)
        # Without a length (SSE, chunked) the body ends when the upstream closes.
        keepalive = sent_length is not None or resp.status in (204, 304) or self.command == "HEAD"
        self.send_header("Connection", "keep-alive" if keepalive else "close")
        self.close_connection = not keepalive
        self.end_headers()
        total = 0
        try:
            if self.command != "HEAD" and resp.status not in (204, 304):
                while block := resp.read1(CHUNK):
                    self.wfile.write(block)
                    self.wfile.flush()
                    total += len(block)
        except (BrokenPipeError, ConnectionResetError):
            self.close_connection = True
        finally:
            conn.close()
        self.access(resp.status, total)

    def tunnel(self) -> None:
        try:
            upstream = socket.create_connection((self.cfg.upstream_host, self.cfg.upstream_port), timeout=10)
        except OSError:
            self.send_bytes(502, b"upstream unavailable", "text/plain")
            return
        head = f"{self.command} {self.path} HTTP/1.1\r\n"
        for key, value in self.headers.items():
            if key.lower() == "host":
                value = f"{self.cfg.upstream_host}:{self.cfg.upstream_port}"
            head += f"{key}: {value}\r\n"
        upstream.sendall(head.encode() + b"\r\n")
        self.access("upgrade", "-")
        client = self.connection
        client.setblocking(True)
        upstream.settimeout(None)
        try:
            pump(client, upstream)
        finally:
            upstream.close()
            self.close_connection = True


def pump(a: socket.socket, b: socket.socket) -> None:
    """Copy bytes both ways until either side closes."""
    sockets = [a, b]
    while True:
        readable, _, broken = select.select(sockets, [], sockets, 120)
        if broken or not readable:
            return
        for src in readable:
            try:
                data = src.recv(CHUNK)
            except OSError:
                return
            if not data:
                return
            try:
                (b if src is a else a).sendall(data)
            except OSError:
                return


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run-id", required=True, help="carried in the command line so qa-lab.sh can match the process")
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--listen-port", type=int, required=True)
    parser.add_argument("--upstream", required=True, help="http://127.0.0.1:PORT of the run's ABS")
    parser.add_argument("--cross-origin-isolated", action="store_true", help="send COOP/COEP headers")
    args = parser.parse_args(argv)
    upstream = urlsplit(args.upstream)
    if upstream.hostname not in ("127.0.0.1", "localhost") or upstream.port is None:
        print("qa-lab-web: upstream must be a loopback host with a port", file=sys.stderr)
        return 2
    cfg = Config()
    cfg.bundle = args.bundle.resolve()
    cfg.upstream_host, cfg.upstream_port, cfg.coi = upstream.hostname, upstream.port, args.cross_origin_isolated
    if not (cfg.bundle / "index.html").is_file():
        print(f"qa-lab-web: {cfg.bundle}/index.html missing", file=sys.stderr)
        return 2
    Handler.cfg = cfg
    mimetypes.add_type("application/wasm", ".wasm")
    server = ThreadingHTTPServer(("127.0.0.1", args.listen_port), Handler)
    server.daemon_threads = True
    print(f"serving {cfg.bundle} on http://127.0.0.1:{args.listen_port} -> ABS {args.upstream}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    threading.current_thread().name = "qa-lab-web"
    raise SystemExit(main())
