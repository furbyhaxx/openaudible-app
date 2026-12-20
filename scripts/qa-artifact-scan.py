#!/usr/bin/env python3
"""Fail when a distribution artifact contains a QA-lab endpoint or lab-only wiring.

    qa-artifact-scan.py FILE...

FILE may be an executable, an APK/AAB/ZIP (every member is scanned), a wasm bundle file or a
directory. Patterns: loopback or emulator-host URLs with a port (`http://127.0.0.1:N`,
`http://localhost:N`, `http://10.0.2.2:N`), the lab paths `/open-audible-qa` and `oa-qa-`, and
the fixture scenario routes `/<scenario>/latest`. Only the pattern and the file or member name
are printed, never surrounding bytes.
"""

from __future__ import annotations

import re
import sys
import zipfile
from pathlib import Path

PATTERNS: dict[str, re.Pattern[bytes]] = {
    "loopback or emulator URL with port": re.compile(rb"https?://(?:127\.0\.0\.1|localhost|10\.0\.2\.2):\d{2,5}"),
    "lab data path": re.compile(rb"open-audible-qa|oa-qa-\d{6}-[0-9a-f]{6}"),
    "fixture scenario route": re.compile(rb"/(?:good|bad-sha|bad-size|bad-magic|truncated|no-asset)/latest"),
    "lab endpoint variable": re.compile(rb"OPENAUDIBLE_UPDATE_API_URL_BASE|OPENAUDIBLE_TEST_WEB_ORIGIN"),
}


def scan_bytes(label: str, data: bytes) -> list[str]:
    return [f"{label}: {name}" for name, pattern in PATTERNS.items() if pattern.search(data)]


def scan_path(path: Path) -> list[str]:
    if path.is_dir():
        return [hit for child in sorted(path.rglob("*")) if child.is_file() for hit in scan_path(child)]
    if zipfile.is_zipfile(path):
        hits: list[str] = []
        with zipfile.ZipFile(path) as archive:
            for member in archive.infolist():
                if not member.is_dir():
                    hits += scan_bytes(f"{path}!{member.filename}", archive.read(member))
        return hits
    return scan_bytes(str(path), path.read_bytes())


def main(argv: list[str]) -> int:
    if not argv:
        print(__doc__, file=sys.stderr)
        return 2
    hits: list[str] = []
    for arg in argv:
        path = Path(arg)
        if not path.exists():
            print(f"qa-artifact-scan: {arg} does not exist", file=sys.stderr)
            return 2
        hits += scan_path(path)
    for hit in hits:
        print(hit)
    print(f"qa-artifact-scan: {'FOUND ' + str(len(hits)) + ' lab reference(s)' if hits else 'clean'}")
    return 1 if hits else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
