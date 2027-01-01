#!/usr/bin/env python3
"""Makes the packs of recorded instruments, and the list of them that the app reads.

    scripts/make-packs.py pack NAME OUT FOLDER...
        Packs instrument folders (WAV files and a map.json) into OUT/NAME.zip, with the
        recordings turned into Ogg. Needs ffmpeg.

    scripts/make-packs.py list OUT ZIP...
        Writes OUT/packs.json for these packs. Upload it to the release beside them.

The zips have no compression, because the recordings are compressed already.
"""

import hashlib
import json
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

RELEASE = "https://github.com/finnmaguire1998/echea-sounds/releases/download/packs-1"
# The oldest version of the app that can play these.
NEEDS = "0.0.0"
# What the list says about each pack. Raise the version when a pack changes.
PACKS = {
    "orchestra": (1, "Orchestra", "Strings, brass, woodwind, mallets and bells"),
    "pianos-and-organs": (1, "Pianos and organs", "Grands, uprights, harpsichords and organs"),
    "guitars-and-basses": (1, "Guitars and basses", "Classical, steel, electric, ukulele, bass"),
    "classic-synths": (1, "Classic synths", "In the character of synths from 1964 to 1996"),
}


def pack(name, out, folders):
    with tempfile.TemporaryDirectory() as work, zipfile.ZipFile(
        Path(out) / f"{name}.zip", "w", zipfile.ZIP_STORED
    ) as packed:
        for folder in map(Path, folders):
            instrument = json.loads((folder / "map.json").read_text())
            for zone in instrument["zones"]:
                source = folder / zone["file"]
                zone["file"] = Path(zone["file"]).with_suffix(".ogg").name
                ogg = Path(work) / zone["file"]
                command = ["ffmpeg", "-v", "error", "-y", "-i", str(source)]
                subprocess.run(command + ["-c:a", "libvorbis", "-q:a", "6", str(ogg)], check=True)
                packed.write(ogg, f"{folder.name}/{zone['file']}")
            packed.writestr(f"{folder.name}/map.json", json.dumps(instrument))
        packed.writestr("pack.json", json.dumps({"id": name}))


def make_list(out, zips):
    packs = []
    for path in map(Path, zips):
        version, name, about = PACKS[path.stem]
        content = path.read_bytes()
        packs.append(
            {
                "id": path.stem,
                "name": name,
                "about": about,
                "size": len(content),
                "version": version,
                "url": f"{RELEASE}/{path.name}",
                "sha256": hashlib.sha256(content).hexdigest(),
                "needs": NEEDS,
            }
        )
    order = list(PACKS)
    packs.sort(key=lambda one: order.index(one["id"]))
    (Path(out) / "packs.json").write_text(json.dumps({"packs": packs}, indent=2) + "\n")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["pack", name, out, *folders] if folders:
            pack(name, out, folders)
        case ["list", out, *zips] if zips:
            make_list(out, zips)
        case _:
            sys.exit(__doc__)
