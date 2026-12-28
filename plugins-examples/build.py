#!/usr/bin/env python3
"""Build .kplug (ZIP) files from the example plugin folders."""
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parent
for plugin_dir in sorted(p for p in ROOT.iterdir() if p.is_dir()):
    manifest = plugin_dir / "plugin.json"
    if not manifest.is_file():
        continue
    out = ROOT / f"{plugin_dir.name}.kplug"
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file in sorted(plugin_dir.rglob("*")):
            if file.is_file():
                zf.write(file, file.relative_to(plugin_dir).as_posix())
    print(f"built {out.name} ({out.stat().st_size} bytes)")
