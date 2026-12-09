#!/usr/bin/env python3
"""Rebuild data/keymap-drawer/ from a checkout of caksoylar/keymap-drawer (MIT).

    git clone https://github.com/caksoylar/keymap-drawer /tmp/kd
    python3 scripts/vendor-keymap-drawer.py /tmp/kd

Needs PyYAML. Writes `data/keymap-drawer/catalog.json` (the ZMK keyboard ->
QMK layout table, the QMK name remapping and the extra layouts keymap-drawer
ships) and `data/keymap-drawer/LICENSE`. Everything the app needs at runtime
is in that one JSON file, so the app itself reads no YAML.

Order matters in all three tables (the first layout of a keyboard is its
default, and prefix remappings are tried in file order), so they are written
as arrays.
"""
import json
import subprocess
import sys
from pathlib import Path

import yaml

KEEP = ("x", "y", "w", "h", "r", "rx", "ry")


def key(k):
    out = {}
    for name in KEEP:
        value = k.get("u") if name == "w" and "w" not in k else k.get(name)
        if value is not None and not (name in ("w", "h") and value == 1) and not (name == "r" and value == 0):
            out[name] = value
        elif name in ("x", "y"):
            out[name] = value
    if "r" not in out:  # a rotation origin means nothing without a rotation
        out.pop("rx", None)
        out.pop("ry", None)
    return out


def main(src: Path, dest: Path) -> None:
    res = src / "resources"
    commit = subprocess.check_output(["git", "-C", str(src), "rev-parse", "HEAD"], text=True).strip()

    table = yaml.safe_load((res / "zmk_keyboard_layouts.yaml").read_text())
    keyboards = {}
    for name, layouts in table.items():
        if name.startswith("_") or not isinstance(layouts, dict):
            continue  # private YAML anchors, empty entries
        entries = []
        for layout_name, spec in layouts.items():
            if "qmk_keyboard" in spec:
                entries.append({"name": layout_name, "qmk": spec["qmk_keyboard"], "layout": spec.get("layout_name")})
            else:  # zmk_shared_layout / ortho_layout: not supported yet
                entries.append({"name": layout_name, "other": sorted(spec)[0]})
        keyboards[name] = entries

    mappings = yaml.safe_load((res / "qmk_keyboard_mappings.yaml").read_text())

    layouts = {}
    for path in sorted((res / "extra_layouts").glob("*.json")):
        info = json.loads(path.read_text())
        layouts[path.stem.replace("@", "/")] = {
            "layouts": [
                {"name": name, "keys": [key(k) for k in value["layout"]]} for name, value in info["layouts"].items()
            ],
            "aliases": info.get("layout_aliases", {}),
        }

    catalog = {
        "source": {"repo": "https://github.com/caksoylar/keymap-drawer", "commit": commit},
        "keyboards": keyboards,
        "qmk_mappings": [[k, v] for k, v in mappings.items()],
        "layouts": layouts,
    }
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "catalog.json").write_text(json.dumps(catalog, separators=(",", ":")) + "\n")
    (dest / "LICENSE").write_text((src / "LICENSE").read_text())
    print(f"{len(keyboards)} keyboards, {len(layouts)} bundled layouts, keymap-drawer {commit[:10]}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]), Path(__file__).resolve().parent.parent / "data" / "keymap-drawer")
