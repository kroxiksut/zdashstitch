# SPDX-License-Identifier: MIT OR Apache-2.0
"""Prepare the next local development commit without touching the Git index."""

import argparse
from datetime import date
import json
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "Cargo.toml"
DEV = re.compile(r"(\d+\.\d+\.\d+)-dev-(\d{6})-([1-9]\d*)")


def next_version(head: str, current: str, today: date) -> str:
    # HEAD is the last consumed number. A pending version is never counted twice.
    pending = DEV.fullmatch(current)
    if not pending:
        raise ValueError("Expected a development version in Cargo.toml")
    base = pending[1]
    previous = DEV.fullmatch(head)
    if head != "0.0.0" and (not previous or previous[1] != base):
        raise ValueError("Review the release or base version change manually")
    stamp = today.strftime("%d%m%y")
    number = int(previous[3]) + 1 if previous and previous[2] == stamp else 1
    return f"{base}-dev-{stamp}-{number}"


def sync_ui(ui: Path, version: str, *, check: bool) -> None:
    for name in ("package.json", "package-lock.json"):
        path = ui / name
        data = json.loads(path.read_bytes())
        roots = [data]
        if name == "package-lock.json":
            roots.append(data["packages"][""])
        if all(root.get("version") == version for root in roots):
            continue
        if check:
            raise SystemExit(f"ui/{name}: expected root version {version}")
        for root in roots:
            root["version"] = version
        path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n",
                        encoding="utf-8", newline="\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify without modifying files")
    args = parser.parse_args()
    head = subprocess.check_output(["git", "show", "HEAD:Cargo.toml"], cwd=ROOT)
    manifest = MANIFEST.read_bytes()
    current = tomllib.loads(manifest.decode())["workspace"]["package"]["version"]
    committed = tomllib.loads(head.decode())["workspace"]["package"]["version"]
    version = next_version(committed, current, date.today())
    if args.check and current != version:
        raise SystemExit(f"Expected {version}, found {current}")
    if not args.check:
        if current != version:
            old = f'version = "{current}"'.encode()
            if manifest.count(old) != 1:
                raise SystemExit("Cannot identify a unique workspace version")
            MANIFEST.write_bytes(manifest.replace(old, f'version = "{version}"'.encode()))
        # Cargo refreshes all inherited member versions and keeps locked dependencies.
        subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1"],
                       cwd=ROOT, stdout=subprocess.DEVNULL, check=True)
    subprocess.run(["cargo", "metadata", "--offline", "--locked", "--format-version", "1"],
                   cwd=ROOT, stdout=subprocess.DEVNULL, check=True)
    sync_ui(ROOT / "ui", version, check=args.check)
    print(version)


if __name__ == "__main__":
    main()
