#!/usr/bin/env python3
"""Private update server for one QA run, speaking the GitHub "latest release" JSON.

    qa-lab-updates.py --run-id RUN --fixtures DIR --listen-port PORT [--self-check]

Point an isolated build at one scenario with
`OPENAUDIBLE_UPDATE_API_URL=http://127.0.0.1:PORT/<scenario>/latest`.

Fixture layout (generated into an empty DIR; edit or add scenarios freely):

    DIR/scenarios/<name>/release.json   GitHub release object. Placeholders: "{BASE}" in URLs is this
                                        server's origin; "digest": "auto" and "size": "auto" are
                                        computed from the asset file.
    DIR/scenarios/<name>/files/<asset>  package bytes served at <BASE>/<name>/files/<asset>
    DIR/scenarios/<name>/behavior.json  optional faults, all keys optional:
        latest_status (int), latest_body (str, raw reply instead of release.json),
        latest_delay_ms, file_status (int), file_delay_ms, file_truncate_at (bytes),
        file_bytes_per_second (throttle, to interrupt a transfer)

Other endpoints: `/latest` (alias of `good`), `/releases` (listing with hashes),
`/<name>/files/<asset>.sha256`, `/__qa/requests`, `POST /__qa/reset`. Binds 127.0.0.1 only and
rejects any Host header that is not loopback or the emulator alias `10.0.2.2`.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import re
import struct
import sys
import threading
import time
import urllib.error
import urllib.request
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

DEFAULT_VERSION = "99.0.0"
PACKAGE_BYTES = 2 * 1024 * 1024
HOST_RE = re.compile(r"^(127\.0\.0\.1|localhost|10\.0\.2\.2)(:\d+)?$")
LINUX_X86 = "openaudible-linux-x86_64"
LINUX_ARM = "openaudible-linux-aarch64"
APK_ARM = "openaudible-arm64-v8a.apk"
APK_X86 = "openaudible-x86_64.apk"


class FixtureError(RuntimeError):
    """The fixture directory is unusable."""


def pad(seed: bytes, size: int) -> bytes:
    out = bytearray()
    block = hashlib.sha256(seed).digest()
    while len(out) < size:
        block = hashlib.sha256(block).digest()
        out += block
    return bytes(out[:size])


def elf_stub(machine: int, label: str) -> bytes:
    """A tiny ELF that exits 0 on x86-64; other machines only carry the right header."""
    code = b"\x31\xff\xb8\x3c\x00\x00\x00\x0f\x05"
    total = 64 + 56 + len(code)
    ehdr = b"\x7fELF\x02\x01\x01\x00" + b"\x00" * 8
    ehdr += struct.pack("<HHIQQQIHHHHHH", 2, machine, 1, 0x400000 + 120, 64, 0, 0, 64, 56, 1, 0, 0, 0)
    phdr = struct.pack("<IIQQQQQQ", 1, 5, 0, 0x400000, 0x400000, total, total, 0x1000)
    return ehdr + phdr + code + pad(label.encode(), PACKAGE_BYTES - total)


def apk_stub(label: str) -> bytes:
    """A ZIP with the PK header the updater checks. It is NOT an installable Android package."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_STORED) as archive:
        archive.writestr("AndroidManifest.xml", f"qa-lab placeholder {label}\n")
        archive.writestr("payload.bin", pad(label.encode(), PACKAGE_BYTES))
    return buf.getvalue()


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def package_set(version: str, tag: str) -> dict[str, bytes]:
    return {
        LINUX_X86: elf_stub(0x3E, f"{tag}-{version}-x86"),
        LINUX_ARM: elf_stub(0xB7, f"{tag}-{version}-arm"),
        APK_ARM: apk_stub(f"{tag}-{version}-arm64"),
        APK_X86: apk_stub(f"{tag}-{version}-x86_64"),
    }


def write_scenario(root: Path, name: str, *, version: str = DEFAULT_VERSION, notes: str = "QA release",
                   packages: dict[str, bytes] | None = None, digest: str | None = "auto", size: str | int = "auto",
                   prerelease: bool = False, draft: bool = False, behavior: dict[str, Any] | None = None,
                   hash_in_notes: bool = False, assets: bool = True) -> None:
    base = root / name
    files = base / "files"
    files.mkdir(parents=True, exist_ok=True)
    pkgs = packages if packages is not None else package_set(version, name)
    entries: list[dict[str, Any]] = []
    for asset, data in pkgs.items():
        (files / asset).write_bytes(data)
        entry: dict[str, Any] = {"name": asset, "browser_download_url": f"{{BASE}}/{name}/files/{asset}", "size": size}
        if digest == "auto":
            entry["digest"] = "auto"
        elif digest is not None:
            entry["digest"] = digest
        entries.append(entry)
        if hash_in_notes:
            notes += f"\n{sha(data)}  {asset}"
    release = {
        "tag_name": f"v{version}", "name": f"QA {name}", "draft": draft, "prerelease": prerelease,
        "body": notes, "html_url": f"{{BASE}}/{name}/", "assets": entries if assets else [],
    }
    (base / "release.json").write_text(json.dumps(release, indent=2) + "\n", encoding="utf-8")
    if behavior:
        (base / "behavior.json").write_text(json.dumps(behavior, indent=2) + "\n", encoding="utf-8")


def generate_defaults(fixtures: Path) -> None:
    root = fixtures / "scenarios"
    write_scenario(root, "good")
    write_scenario(root, "good-notes-hash", digest=None, hash_in_notes=True)
    write_scenario(root, "bad-sha", digest="sha256:" + "0" * 64)
    write_scenario(root, "bad-size", size=12345)
    bad = {k: b"not a package: wrong magic\n" + pad(k.encode(), PACKAGE_BYTES) for k in (LINUX_X86, LINUX_ARM, APK_ARM, APK_X86)}
    write_scenario(root, "bad-magic", packages=bad)
    write_scenario(root, "older", version="0.0.1")
    write_scenario(root, "prerelease", prerelease=True)
    write_scenario(root, "draft", draft=True)
    write_scenario(root, "no-asset", assets=False)
    write_scenario(root, "truncated", behavior={"file_truncate_at": PACKAGE_BYTES // 2})
    write_scenario(root, "slow", behavior={"file_bytes_per_second": 256 * 1024})
    write_scenario(root, "unavailable", behavior={"latest_status": 503})
    write_scenario(root, "file-unavailable", behavior={"file_status": 503})
    write_scenario(root, "slow-latest", behavior={"latest_delay_ms": 20000})
    write_scenario(root, "malformed", behavior={"latest_body": "{\"tag_name\": "})


class Scenarios:
    """Scenario directory view: release documents, asset hashes and behaviour."""

    def __init__(self, fixtures: Path) -> None:
        self.root = fixtures / "scenarios"
        if not self.root.is_dir():
            raise FixtureError(f"{self.root} missing")

    def names(self) -> list[str]:
        return sorted(p.name for p in self.root.iterdir() if (p / "release.json").is_file())

    def behavior(self, name: str) -> dict[str, Any]:
        path = self.root / name / "behavior.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}

    def asset_path(self, name: str, asset: str) -> Path | None:
        base = (self.root / name / "files").resolve()
        path = (base / asset).resolve()
        return path if path.is_file() and path.is_relative_to(base) else None

    def release(self, name: str, origin: str) -> dict[str, Any]:
        doc = json.loads((self.root / name / "release.json").read_text(encoding="utf-8"))
        text = json.dumps(doc).replace("{BASE}", origin)
        doc = json.loads(text)
        for asset in doc.get("assets", []):
            path = self.asset_path(name, asset["name"])
            if asset.get("digest") == "auto":
                if path is None:
                    raise FixtureError(f"{name}/{asset['name']}: file missing")
                asset["digest"] = "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()
            if asset.get("size") == "auto":
                asset["size"] = path.stat().st_size if path else 0
        return doc  # type: ignore[no-any-return]

    def validate(self) -> None:
        for name in self.names():
            doc = self.release(name, "http://127.0.0.1:1")
            urls = [a["browser_download_url"] for a in doc.get("assets", [])] + [doc.get("html_url", "")]
            for url in urls:
                if url and not url.startswith("http://127.0.0.1:1/"):
                    raise FixtureError(f"{name}: URL {url!r} leaves the lab origin")


class State:
    """Request log shared across handler threads."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.requests: list[dict[str, Any]] = []

    def add(self, method: str, path: str, status: int, host: str) -> None:
        with self.lock:
            self.requests.append({"t": round(time.time(), 3), "method": method, "path": path, "status": status, "host": host})

    def reset(self) -> None:
        with self.lock:
            self.requests.clear()


def make_handler(scenarios: Scenarios, state: State, port: int) -> type[BaseHTTPRequestHandler]:
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        server_version = "qa-lab-updates"

        def log_message(self, format: str, *args: object) -> None:  # noqa: A002
            return

        def origin(self) -> str:
            return f"http://{self.headers.get('Host', f'127.0.0.1:{port}')}"

        def reply(self, status: int, body: bytes, ctype: str = "application/json", extra: dict[str, str] | None = None) -> None:
            self.send_response(status)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            for key, value in (extra or {}).items():
                self.send_header(key, value)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)
            self.done(status)

        def done(self, status: int) -> None:
            state.add(self.command, self.path.split("?")[0], status, self.headers.get("Host", ""))

        def do_HEAD(self) -> None:
            self.do_GET()

        def do_POST(self) -> None:
            if self.path == "/__qa/reset":
                state.reset()
                self.reply(200, b"{}")
            else:
                self.reply(404, b'{"message":"Not Found"}')

        def do_GET(self) -> None:
            if not HOST_RE.match(self.headers.get("Host", "")):
                self.reply(400, b'{"message":"host not allowed"}')
                return
            path = self.path.split("?")[0].rstrip("/") or "/"
            if path == "/__qa/requests":
                with state.lock:
                    payload = json.dumps(state.requests).encode()
                self.reply(200, payload)
                return
            if path == "/latest":
                path = "/good/latest"
            if path == "/releases":
                self.reply(200, json.dumps(self.listing()).encode())
                return
            match = re.fullmatch(r"/([\w.-]+)/(latest|files/([^/]+))", path)
            if match is None or match[1] not in scenarios.names():
                self.reply(404, b'{"message":"Not Found"}')
                return
            name = match[1]
            behavior = scenarios.behavior(name)
            if match[2] == "latest":
                self.latest(name, behavior)
            else:
                self.asset(name, match[3], behavior)

        def listing(self) -> dict[str, Any]:
            out: dict[str, Any] = {}
            for name in scenarios.names():
                doc = scenarios.release(name, self.origin())
                out[name] = {
                    "version": doc["tag_name"],
                    "assets": [{"name": a["name"], "size": a.get("size"), "sha256": str(a.get("digest", "")).removeprefix("sha256:")}
                               for a in doc.get("assets", [])],
                    "behavior": scenarios.behavior(name),
                }
            return out

        def latest(self, name: str, behavior: dict[str, Any]) -> None:
            time.sleep(behavior.get("latest_delay_ms", 0) / 1000)
            if "latest_status" in behavior:
                self.reply(behavior["latest_status"], b'{"message":"qa fault"}')
            elif "latest_body" in behavior:
                self.reply(200, behavior["latest_body"].encode())
            else:
                self.reply(200, json.dumps(scenarios.release(name, self.origin()), indent=2).encode())

        def asset(self, name: str, asset: str, behavior: dict[str, Any]) -> None:
            time.sleep(behavior.get("file_delay_ms", 0) / 1000)
            if "file_status" in behavior:
                self.reply(behavior["file_status"], b"qa fault", "text/plain")
                return
            hash_only = asset.endswith(".sha256")
            path = scenarios.asset_path(name, asset.removesuffix(".sha256") if hash_only else asset)
            if path is None:
                self.reply(404, b"not found", "text/plain")
                return
            data = path.read_bytes()
            if hash_only:
                self.reply(200, f"{sha(data)}  {path.name}\n".encode(), "text/plain")
                return
            self.stream(data, behavior)

        def stream(self, data: bytes, behavior: dict[str, Any]) -> None:
            total = len(data)
            start, end, status = 0, total - 1, 200
            match = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
            if match:
                start = int(match[1])
                end = min(int(match[2]), total - 1) if match[2] else total - 1
                if start >= total:
                    self.reply(416, b"", "text/plain", {"Content-Range": f"bytes */{total}"})
                    return
                status = 206
            self.send_response(status)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(end - start + 1))
            self.send_header("Accept-Ranges", "bytes")
            if status == 206:
                self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
            self.end_headers()
            cut = behavior.get("file_truncate_at")
            rate = behavior.get("file_bytes_per_second")
            sent = 0
            try:
                if self.command != "HEAD":
                    offset = start
                    while offset <= end:
                        step = min(64 * 1024 if not rate else max(rate // 10, 1), end - offset + 1)
                        if cut is not None and offset + step > cut:
                            step = max(cut - offset, 0)
                            self.wfile.write(data[offset:offset + step])
                            self.wfile.flush()
                            sent += step
                            self.close_connection = True
                            break
                        self.wfile.write(data[offset:offset + step])
                        self.wfile.flush()
                        offset += step
                        sent += step
                        if rate:
                            time.sleep(0.1)
            except (BrokenPipeError, ConnectionResetError):
                self.close_connection = True
            self.done(status)

    return Handler


def self_check(port: int, scenarios: Scenarios) -> None:
    """Client-side check against the running server: every scenario is parseable and self-contained."""
    base = f"http://127.0.0.1:{port}"
    for name in scenarios.names():
        behavior = scenarios.behavior(name)
        if behavior:
            continue
        with urllib.request.urlopen(f"{base}/{name}/latest", timeout=10) as resp:
            doc = json.load(resp)
        for asset in doc["assets"]:
            if not asset["browser_download_url"].startswith(base + "/"):
                raise FixtureError(f"{name}: asset URL leaves {base}")
            digest = str(asset.get("digest", "")).removeprefix("sha256:")
            if not digest:
                continue
            with urllib.request.urlopen(asset["browser_download_url"], timeout=30) as resp:
                body = resp.read()
            if sha(body) != digest and name not in {"bad-sha"}:
                raise FixtureError(f"{name}/{asset['name']}: served bytes do not match the listed digest")
    urllib.request.urlopen(urllib.request.Request(f"{base}/__qa/reset", method="POST"), timeout=5).read()
    print(f"update server self-check ok at {base} ({len(scenarios.names())} scenarios)")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run-id", required=True, help="carried in the command line so qa-lab.sh can match the process")
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--listen-port", type=int, required=True)
    parser.add_argument("--self-check", action="store_true", help="check a running server and exit")
    args = parser.parse_args(argv)
    fixtures: Path = args.fixtures.resolve()
    try:
        if not args.self_check and not (fixtures / "scenarios").is_dir():
            generate_defaults(fixtures)
            print(f"generated default scenarios in {fixtures}", flush=True)
        scenarios = Scenarios(fixtures)
        scenarios.validate()
        if args.self_check:
            self_check(args.listen_port, scenarios)
            return 0
    except (FixtureError, OSError, urllib.error.URLError, ValueError) as error:
        print(f"qa-lab-updates: {error}", file=sys.stderr)
        return 1
    state = State()
    server = ThreadingHTTPServer(("127.0.0.1", args.listen_port), make_handler(scenarios, state, args.listen_port))
    server.daemon_threads = True
    print(f"serving {fixtures} on http://127.0.0.1:{args.listen_port}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
