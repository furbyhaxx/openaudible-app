#!/usr/bin/env python3
"""Seed, verify and steer the disposable Audiobookshelf of one `qa-lab.sh` run.

Commands (run through `qa-lab.sh`, which owns the run directory):

    seed              initialise ABS, create libraries and accounts, scan, verify against the manifest
    verify            recheck accounts, libraries, item counts, durations and media ranges
    user revoke|restore NAME
    swap-libraries    swap the display order of the two book libraries
    web-check         against the run's web front end: secure context, login, cover and a range seek

Credentials come from `<run>/secrets.env`; nothing secret is printed.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

LIBRARIES = (("main", "QA Audiobooks", "/audiobooks/main"), ("kids", "Kids Audiobooks", "/audiobooks/kids"))
SCAN_TIMEOUT = 180
USERS = ("qa-a", "qa-b", "qa-ro", "qa-revoked")


class LabError(RuntimeError):
    """A seeding or verification step failed."""


def read_env(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if "=" in line and not line.startswith("#"):
            key, _, value = line.partition("=")
            out[key] = value
    return out


class Api:
    """Minimal JSON client for one origin. Never prints headers, bodies or tokens."""

    def __init__(self, base: str) -> None:
        self.base = base.rstrip("/")
        self.token: str | None = None

    def request(self, method: str, path: str, body: Any = None, headers: dict[str, str] | None = None,
                expect: tuple[int, ...] = (200,)) -> tuple[int, dict[str, str], bytes]:
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method)
        if data is not None:
            req.add_header("Content-Type", "application/json")
        if self.token:
            req.add_header("Authorization", f"Bearer {self.token}")
        for key, value in (headers or {}).items():
            req.add_header(key, value)
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                status, head, payload = resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()
        except urllib.error.HTTPError as error:
            status, head, payload = error.code, {k.lower(): v for k, v in error.headers.items()}, error.read()
        if status not in expect:
            raise LabError(f"{method} {path.split('?')[0]} -> HTTP {status}")
        return status, head, payload

    def json(self, method: str, path: str, body: Any = None, expect: tuple[int, ...] = (200,)) -> Any:
        _, _, payload = self.request(method, path, body, expect=expect)
        return json.loads(payload) if payload else None

    def login(self, username: str, password: str) -> dict[str, Any]:
        data = self.json("POST", "/login", {"username": username, "password": password})
        user = data["user"]
        self.token = user.get("token") or data.get("accessToken")
        if not self.token:
            raise LabError("login returned no token")
        return user  # type: ignore[no-any-return]


class Lab:
    """State of one run directory."""

    def __init__(self, run_dir: Path) -> None:
        self.dir = run_dir
        self.env = {**read_env(run_dir / "run.env"), **read_env(run_dir / "secrets.env")}
        self.manifest = json.loads((run_dir / "manifest.json").read_text(encoding="utf-8"))
        self.base = self.env["OPENAUDIBLE_TEST_SERVER"]

    def creds(self, name: str) -> tuple[str, str]:
        match name:
            case "qa-a":
                return self.env["OPENAUDIBLE_TEST_USERNAME"], self.env["OPENAUDIBLE_TEST_PASSWORD"]
            case "qa-b":
                return self.env["OA_QA_B_USERNAME"], self.env["OA_QA_B_PASSWORD"]
            case "qa-ro":
                return self.env["OA_QA_READONLY_USERNAME"], self.env["OA_QA_READONLY_PASSWORD"]
            case "qa-revoked":
                return self.env["OA_QA_REVOKED_USERNAME"], self.env["OA_QA_REVOKED_PASSWORD"]
            case "qa-root":
                return self.env["OA_QA_ROOT_USERNAME"], self.env["OA_QA_ROOT_PASSWORD"]
        raise LabError(f"unknown account {name!r}; known: {', '.join(USERS)}")

    def api(self, account: str, base: str | None = None) -> Api:
        api = Api(base or self.base)
        api.login(*self.creds(account))
        return api

    def append_secret(self, key: str, value: str) -> None:
        path = self.dir / "secrets.env"
        with path.open("a", encoding="utf-8") as handle:
            handle.write(f"{key}={value}\n")
        os.chmod(path, 0o600)


def log(message: str) -> None:
    print(f"qa-lab seed: {message}", file=sys.stderr)


def expected_books(lab: Lab, key: str) -> list[dict[str, Any]]:
    return [b for b in lab.manifest["books"] if b["library"] == key]


def wait_scan(api: Api, library_id: str, expected: int) -> list[dict[str, Any]]:
    deadline = time.monotonic() + SCAN_TIMEOUT
    items: list[dict[str, Any]] = []
    while time.monotonic() < deadline:
        data = api.json("GET", f"/api/libraries/{library_id}/items?limit=100&minified=1")
        items = data["results"]
        if data["total"] == expected and all(i["media"].get("duration", 0) > 0 for i in items):
            return items
        time.sleep(2)
    raise LabError(f"library {library_id}: expected {expected} scanned items, found {len(items)}")


def seed(lab: Lab) -> None:
    anon = Api(lab.base)
    status = anon.json("GET", "/status")
    log(f"ABS {status.get('serverVersion')} (isInit={status.get('isInit')})")
    if not status.get("isInit"):
        root_user, root_pass = lab.creds("qa-root")
        anon.request("POST", "/init", {"newRoot": {"username": root_user, "password": root_pass}})
    root = lab.api("qa-root")
    ids: dict[str, Any] = {"abs_version": status.get("serverVersion"), "libraries": {}, "items": {}}
    for key, name, path in LIBRARIES:
        lib = root.json("POST", "/api/libraries", {
            "name": name, "mediaType": "book", "icon": "audiobookshelf",
            "folders": [{"fullPath": path}], "provider": "audible",
            "settings": {"coverAspectRatio": 1, "disableWatcher": True, "skipMatchingMediaWithAsin": True},
        })
        ids["libraries"][key] = {"id": lib["id"], "name": name}
        root.request("POST", f"/api/libraries/{lib['id']}/scan?force=1")
    for key, _, _ in LIBRARIES:
        lib_id = ids["libraries"][key]["id"]
        items = wait_scan(root, lib_id, len(expected_books(lab, key)))
        for item in items:
            ids["items"][item["media"]["metadata"]["title"]] = {"id": item["id"], "library": key}
    for username, perms in (
        ("qa-a", {"download": True, "update": False, "delete": False, "upload": False}),
        ("qa-b", {"download": True, "update": False, "delete": False, "upload": False}),
        ("qa-ro", {"download": False, "update": False, "delete": False, "upload": False}),
        ("qa-revoked", {"download": True, "update": False, "delete": False, "upload": False}),
    ):
        _, password = lab.creds(username)
        root.json("POST", "/api/users", {
            "username": username, "password": password, "type": "user", "isActive": True,
            "permissions": {**perms, "accessAllLibraries": True, "accessAllTags": True, "accessExplicitContent": True},
        })
    revoked = lab.api("qa-revoked")
    assert revoked.token
    lab.append_secret("OA_QA_REVOKED_TOKEN", revoked.token)
    set_active(root, "qa-revoked", False)
    (lab.dir / "ids.json").write_text(json.dumps(ids, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    verify(lab)
    log("seeded and verified")


def user_id(root: Api, name: str) -> str:
    for user in root.json("GET", "/api/users")["users"]:
        if user["username"] == name:
            return user["id"]  # type: ignore[no-any-return]
    raise LabError(f"no account {name}")


def set_active(root: Api, name: str, active: bool) -> None:
    root.json("PATCH", f"/api/users/{user_id(root, name)}", {"isActive": active})


def ordered_libraries(api: Api) -> list[dict[str, Any]]:
    libs = api.json("GET", "/api/libraries")["libraries"]
    return sorted(libs, key=lambda lib: lib["displayOrder"])  # type: ignore[no-any-return]


def check(condition: bool, message: str, failures: list[str]) -> None:
    if not condition:
        failures.append(message)


def verify(lab: Lab) -> None:
    ids = json.loads((lab.dir / "ids.json").read_text(encoding="utf-8"))
    failures: list[str] = []
    apis = {name: lab.api(name) for name in ("qa-a", "qa-b", "qa-ro")}
    views: dict[str, dict[str, tuple[int, list[str]]]] = {}
    for name, api in apis.items():
        libs = {lib["id"]: lib for lib in api.json("GET", "/api/libraries")["libraries"]}
        view: dict[str, tuple[int, list[str]]] = {}
        for key, info in ids["libraries"].items():
            lib = libs.get(info["id"])
            check(lib is not None and lib["name"] == info["name"], f"{name}: library {info['name']} missing", failures)
            data = api.json("GET", f"/api/libraries/{info['id']}/items?limit=100&minified=1")
            want = len(expected_books(lab, key))
            check(data["total"] == want, f"{name}: {info['name']} has {data['total']} items, expected {want}", failures)
            view[key] = (data["total"], sorted(i["id"] for i in data["results"]))
        views[name] = view
    check(views["qa-a"] == views["qa-b"], "accounts A and B do not see the same library and item IDs", failures)
    check(views["qa-a"] == views["qa-ro"], "read-only account does not see the same IDs", failures)

    me_ro = apis["qa-ro"].json("GET", "/api/me")
    check(not me_ro["permissions"]["download"], "read-only account may download", failures)
    check(not me_ro["permissions"]["update"], "read-only account may update", failures)

    a = apis["qa-a"]
    for book in lab.manifest["books"]:
        info = ids["items"].get(book["title"])
        if info is None:
            failures.append(f"missing item {book['title']!r}")
            continue
        item = a.json("GET", f"/api/items/{info['id']}?expanded=1")
        audio = [f for f in book["files"] if f["path"].endswith((".m4b", ".mp3"))]
        want_duration = sum(f["duration"] for f in audio)
        check(abs(item["media"]["duration"] - want_duration) < 1.5,
              f"{book['title']}: duration {item['media']['duration']:.1f}s, expected {want_duration:.1f}s", failures)
        check(len(item["media"]["audioFiles"]) == len(audio), f"{book['title']}: wrong audio file count", failures)
        want_chapters = len(audio[0]["chapters"]) if len(audio) == 1 else len(audio)
        check(len(item["media"].get("chapters", [])) == want_chapters,
              f"{book['title']}: {len(item['media'].get('chapters', []))} chapters, expected {want_chapters}", failures)
        check_media(a, info["id"], item, failures, book["title"])
    unique = [t for t in ids["items"] if "Zanzibar Quartz" in t]
    check(len(unique) == 1, "unique server title is not unique", failures)

    revoked = Api(lab.base)
    revoked.token = lab.env.get("OA_QA_REVOKED_TOKEN")
    status, _, _ = revoked.request("GET", "/api/me", expect=(200, 401, 403))
    check(status in (401, 403), f"revoked session still works (HTTP {status})", failures)
    if failures:
        raise LabError("verification failed:\n  " + "\n  ".join(failures))
    log(f"verified {len(lab.manifest['books'])} items, 2 libraries, 3 live accounts, 1 revoked session")


def check_media(api: Api, item_id: str, item: dict[str, Any], failures: list[str], title: str) -> None:
    status, head, body = api.request("GET", f"/api/items/{item_id}/cover", expect=(200, 404))
    check(status == 200 and head.get("content-type", "").startswith("image/") and len(body) > 0,
          f"{title}: no cover", failures)
    ino = item["media"]["audioFiles"][0]["ino"]
    status, head, body = api.request("GET", f"/api/items/{item_id}/file/{ino}",
                                     headers={"Range": "bytes=100-199"}, expect=(200, 206))
    check(status == 206 and len(body) == 100 and head.get("content-range", "").startswith("bytes 100-199/"),
          f"{title}: range request not honoured (HTTP {status}, {len(body)} bytes)", failures)


def swap_libraries(lab: Lab) -> None:
    root = lab.api("qa-root")
    libs = ordered_libraries(root)
    payload = [{"id": lib["id"], "newOrder": len(libs) - index} for index, lib in enumerate(libs)]
    root.json("POST", "/api/libraries/order", payload)
    names = [lib["name"] for lib in ordered_libraries(root)]
    log("library order now: " + ", ".join(names))


def secure_context_probe(origin: str, scratch: Path) -> str:
    """Return a verdict on window.isSecureContext for the origin, using headless Chrome when present."""
    chrome = shutil.which("google-chrome-stable") or shutil.which("google-chrome") or shutil.which("chromium")
    if chrome is None:
        return "UNVERIFIED (no Chrome found); loopback http origins are potentially trustworthy"
    with tempfile.TemporaryDirectory(prefix="chrome-", dir=scratch) as profile:
        proc = subprocess.run(
            [chrome, "--headless=new", "--no-sandbox", "--disable-gpu", f"--user-data-dir={profile}",
             "--virtual-time-budget=3000", "--dump-dom", origin + "/__qa/secure-context"],
            capture_output=True, text=True, timeout=60, check=False)
    if "isSecureContext=true" in proc.stdout:
        return "true"
    if "isSecureContext=false" in proc.stdout:
        return "false"
    return f"UNVERIFIED (probe produced no result, Chrome exit {proc.returncode})"


def web_check(lab: Lab) -> None:
    origin = lab.env["OPENAUDIBLE_TEST_WEB_ORIGIN"]
    failures: list[str] = []
    secure = secure_context_probe(origin, lab.dir)
    check(secure != "false", "window.isSecureContext is false on the web origin", failures)
    api = lab.api("qa-a", base=origin)
    ids = json.loads((lab.dir / "ids.json").read_text(encoding="utf-8"))
    title = "QA Chaptered With Art"
    item_id = ids["items"][title]["id"]
    item = api.json("GET", f"/api/items/{item_id}?expanded=1")
    check_media(api, item_id, item, failures, title)
    ino = item["media"]["audioFiles"][0]["ino"]
    total = item["media"]["audioFiles"][0]["metadata"]["size"]
    start = total // 2
    status, head, body = api.request("GET", f"/api/items/{item_id}/file/{ino}",
                                     headers={"Range": f"bytes={start}-{start + 63}"}, expect=(200, 206))
    check(status == 206 and len(body) == 64 and head.get("content-range") == f"bytes {start}-{start + 63}/{total}",
          "mid-file seek through the web origin returned the wrong range", failures)
    if failures:
        raise LabError("web check failed:\n  " + "\n  ".join(failures))
    print(f"web check ok at {origin}: isSecureContext={secure}, login, cover and range seek via the same origin")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run-dir", type=Path, required=True)
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name in ("seed", "verify", "swap-libraries", "web-check"):
        sub.add_parser(name)
    user = sub.add_parser("user")
    user.add_argument("action", choices=("revoke", "restore"))
    user.add_argument("name")
    args = parser.parse_args(argv)
    lab = Lab(args.run_dir.resolve())
    try:
        match args.cmd:
            case "seed":
                seed(lab)
            case "verify":
                verify(lab)
            case "swap-libraries":
                swap_libraries(lab)
            case "web-check":
                web_check(lab)
            case "user":
                if args.name not in USERS:
                    raise LabError(f"unknown account {args.name!r}; known: {', '.join(USERS)}")
                set_active(lab.api("qa-root"), args.name, args.action == "restore")
                log(f"{args.name}: {args.action}d")
    except (LabError, urllib.error.URLError, KeyError, OSError) as error:
        print(f"qa-lab seed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
