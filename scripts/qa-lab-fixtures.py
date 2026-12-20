#!/usr/bin/env python3
"""Generate the labelled QA audio fixtures for `scripts/qa-lab.sh up`.

Layout written under OUT:

    server/main/<Author>/<Title>/...      first ABS library ("QA Audiobooks")
    server/kids/<Author>/<Title>/...      second ABS library ("Kids Audiobooks")
    local/...                             local-folder library with twins and cached media
    manifest.json                         expected lengths, offsets, sizes and hashes

Every audio segment is a sine tone whose frequency identifies it, so a recording or a
spectrum shows which track or chapter actually played. Only FFmpeg and the standard library
are used. The output is deterministic per GENERATOR_VERSION; the caller caches it.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

GENERATOR_VERSION = 1
SAMPLE_RATE = 22050
BITRATE = "32k"

# Frequency (Hz) of each labelled tone. Keep them far apart so they are easy to tell apart.
TONE_LOW = 330
TONE_A = 440
TONE_B = 554
TONE_HIGH = 660
TONE_KIDS_1 = 523
TONE_KIDS_2 = 784
TONE_UNIQUE = 880
TONE_NEAR = 988


@dataclass(frozen=True)
class Segment:
    """One tone: its label, frequency and length in seconds."""

    label: str
    freq: int
    seconds: int


@dataclass
class Book:
    """A generated book: where it goes, and what the files must contain."""

    library: str
    author: str
    title: str
    segments: list[Segment]
    layout: str  # "m4b" (one file, chapters per segment), "m4b-nochap", "tracks" (one mp3 per segment)
    cover: str | None = None  # "embedded", "folder" or None
    color: str = "0x3366cc"
    files: list[Path] = field(default_factory=list)


class FixtureError(RuntimeError):
    """Raised when FFmpeg or the filesystem cannot produce a fixture."""


def run(argv: list[str]) -> str:
    """Run a command, returning stdout; raise FixtureError with its stderr on failure."""
    proc = subprocess.run(argv, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise FixtureError(f"{argv[0]} failed ({proc.returncode}): {proc.stderr.strip()[-600:]}")
    return proc.stdout


def ffmpeg(args: list[str]) -> None:
    run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y", *args])


def sine_inputs(segments: list[Segment]) -> list[str]:
    out: list[str] = []
    for seg in segments:
        out += ["-f", "lavfi", "-i", f"sine=frequency={seg.freq}:sample_rate={SAMPLE_RATE}:duration={seg.seconds}"]
    return out


def make_cover(path: Path, color: str) -> None:
    ffmpeg(["-f", "lavfi", "-i", f"color=c={color}:s=600x600:d=1", "-frames:v", "1", str(path)])


def chapter_metadata(segments: list[Segment]) -> str:
    lines = [";FFMETADATA1"]
    start = 0
    for seg in segments:
        end = start + seg.seconds * 1000
        lines += ["[CHAPTER]", "TIMEBASE=1/1000", f"START={start}", f"END={end}", f"title={seg.label}"]
        start = end
    return "\n".join(lines) + "\n"


def write_m4b(book: Book, dest: Path, scratch: Path, *, chapters: bool) -> Path:
    dest.mkdir(parents=True, exist_ok=True)
    out = dest / f"{book.title}.m4b"
    n = len(book.segments)
    args = sine_inputs(book.segments)
    concat = "".join(f"[{i}:a]" for i in range(n)) + f"concat=n={n}:v=0:a=1[a]"
    maps = ["-filter_complex", concat, "-map", "[a]"]
    next_input = n
    if book.cover == "embedded":
        cover = scratch / f"{book.title}.jpg"
        make_cover(cover, book.color)
        args += ["-i", str(cover)]
        maps += ["-map", f"{next_input}:v", "-c:v", "mjpeg", "-disposition:v:0", "attached_pic"]
        next_input += 1
    if chapters:
        meta = scratch / f"{book.title}.ffmeta"
        meta.write_text(chapter_metadata(book.segments), encoding="utf-8")
        args += ["-i", str(meta)]
        maps += ["-map_metadata", str(next_input)]
    tags = ["-metadata", f"title={book.title}", "-metadata", f"artist={book.author}", "-metadata", "album=" + book.title]
    ffmpeg([*args, *maps, "-c:a", "aac", "-b:a", BITRATE, "-ac", "1", "-ar", str(SAMPLE_RATE), *tags, str(out)])
    return out


def write_tracks(book: Book, dest: Path) -> list[Path]:
    dest.mkdir(parents=True, exist_ok=True)
    files: list[Path] = []
    for index, seg in enumerate(book.segments, start=1):
        out = dest / f"{index:02d} - {seg.label}.mp3"
        ffmpeg(
            [*sine_inputs([seg]), "-c:a", "libmp3lame", "-b:a", BITRATE, "-ac", "1", "-ar", str(SAMPLE_RATE),
             "-metadata", f"title={seg.label}", "-metadata", f"album={book.title}",
             "-metadata", f"artist={book.author}", "-metadata", f"track={index}", str(out)]
        )
        files.append(out)
    return files


def build_book(book: Book, root: Path, scratch: Path) -> None:
    dest = root / book.library / book.author / book.title
    if book.layout == "tracks":
        book.files = write_tracks(book, dest)
    else:
        book.files = [write_m4b(book, dest, scratch, chapters=book.layout == "m4b")]
    if book.cover == "folder":
        cover = dest / "cover.jpg"
        make_cover(cover, book.color)
        book.files.append(cover)


def books() -> list[Book]:
    qa = "QA Author"
    return [
        Book("main", qa, "QA Single Tone", [Segment("Tone A", TONE_A, 10)], "m4b-nochap", "folder", "0x2e7d32"),
        Book("main", qa, "QA Two Tracks", [Segment("Low", TONE_LOW, 8), Segment("High", TONE_HIGH, 8)], "tracks", "folder", "0xc62828"),
        Book("main", qa, "QA Chaptered With Art",
             [Segment("Chapter One", TONE_A, 20), Segment("Chapter Two", TONE_B, 20), Segment("Chapter Three", TONE_HIGH, 20)],
             "m4b", "embedded", "0x6a1b9a"),
        Book("main", qa, "QA Credits Book",
             [Segment("Opening", TONE_A, 30), Segment("Story", TONE_B, 120), Segment("Credits", TONE_LOW, 60)],
             "m4b", "folder", "0xef6c00"),
        Book("main", qa, "QA No Chapters", [Segment("Only Tone", TONE_B, 30)], "m4b-nochap", "folder", "0x00838f"),
        Book("main", qa, "QA Unique Zanzibar Quartz", [Segment("Zanzibar", TONE_UNIQUE, 15)], "m4b-nochap", "folder", "0xad1457"),
        Book("kids", "QA Kids Author", "Kids Story One", [Segment("Kids One", TONE_KIDS_1, 12)], "m4b-nochap", "folder", "0xf9a825"),
        Book("kids", "QA Kids Author", "Kids Story Two", [Segment("Kids Two", TONE_KIDS_2, 12)], "m4b-nochap", "folder", "0x1565c0"),
    ]


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def probe(path: Path) -> dict[str, Any]:
    raw = run(["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_chapters", str(path)])
    return json.loads(raw)  # type: ignore[no-any-return]


def describe(path: Path, root: Path) -> dict[str, Any]:
    entry: dict[str, Any] = {"path": path.relative_to(root).as_posix(), "bytes": path.stat().st_size, "sha256": sha256(path)}
    if path.suffix in {".m4b", ".mp3"}:
        info = probe(path)
        entry["duration"] = round(float(info["format"]["duration"]), 3)
        entry["chapters"] = [
            {"start": round(float(c["start_time"]), 3), "end": round(float(c["end_time"]), 3), "title": c.get("tags", {}).get("title", "")}
            for c in info.get("chapters", [])
        ]
    return entry


def make_local_library(local: Path, server_root: Path, scratch: Path) -> list[Path]:
    """Six local twins of the unique server title, an unrelated near-match, plus cached media."""
    unique = next(b for b in books() if b.title == "QA Unique Zanzibar Quartz")
    src = server_root / "main" / unique.author / unique.title / f"{unique.title}.m4b"
    made: list[Path] = []
    twins = [
        local / "QA Unique Zanzibar Quartz" / "QA Unique Zanzibar Quartz.m4b",
        local / "QA Author" / "QA Unique Zanzibar Quartz" / "QA Unique Zanzibar Quartz.m4b",
        local / "qa unique zanzibar quartz.m4b",
        local / "QA Unique Zanzibar Quartz - QA Author.m4b",
        local / "QA Unique Zanzibar Quartz (Unabridged)" / "audio.m4b",
        local / "Copies" / "QA Unique Zanzibar Quartz.m4b",
    ]
    for twin in twins:
        twin.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, twin)
        made.append(twin)
    near = Book("local", "QA Other", "QA Unique Zanzibar Quarts", [Segment("Near Miss", TONE_NEAR, 15)], "m4b-nochap", "folder", "0x455a64")
    near_dest = local / "QA Other" / near.title
    made.append(write_m4b(near, near_dest, scratch, chapters=False))
    chaptered = server_root / "main" / "QA Author" / "QA Chaptered With Art" / "QA Chaptered With Art.m4b"
    cache = local / "Cache" / "QA Chaptered With Art" / chaptered.name
    cache.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(chaptered, cache)
    made.append(cache)
    nochap = server_root / "main" / "QA Author" / "QA No Chapters" / "QA No Chapters.m4b"
    nochap_dest = local / "Cache" / "QA No Chapters" / nochap.name
    nochap_dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(nochap, nochap_dest)
    made.append(nochap_dest)
    return made


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out", type=Path, help="empty output directory")
    args = parser.parse_args(argv)
    out: Path = args.out.resolve()
    for tool in ("ffmpeg", "ffprobe"):
        if shutil.which(tool) is None:
            print(f"qa-lab-fixtures: {tool} is required", file=sys.stderr)
            return 1
    if out.exists() and any(out.iterdir()):
        print(f"qa-lab-fixtures: {out} is not empty", file=sys.stderr)
        return 1
    scratch = out / ".scratch"
    scratch.mkdir(parents=True, exist_ok=True)
    server = out / "server"
    entries: list[dict[str, Any]] = []
    try:
        for book in books():
            build_book(book, server, scratch)
            entries.append({
                "library": book.library,
                "author": book.author,
                "title": book.title,
                "layout": book.layout,
                "cover": book.cover,
                "segments": [{"label": s.label, "hz": s.freq, "seconds": s.seconds} for s in book.segments],
                "files": [describe(f, out) for f in book.files],
            })
        local_files = make_local_library(out / "local", server, scratch)
    except FixtureError as error:
        print(f"qa-lab-fixtures: {error}", file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    manifest = {
        "generator_version": GENERATOR_VERSION,
        "books": entries,
        "local": [describe(f, out) for f in local_files],
        "notes": {
            "unique_server_title": "QA Unique Zanzibar Quartz",
            "near_match": "QA Unique Zanzibar Quarts (local only, unrelated content)",
            "twins": "six local copies of the unique title under local/",
        },
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
