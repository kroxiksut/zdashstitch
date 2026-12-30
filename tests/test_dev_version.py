# SPDX-License-Identifier: MIT OR Apache-2.0
from datetime import date
import json

import pytest

from tools.prepare_dev_version import next_version, sync_ui


@pytest.mark.parametrize(
    "head,current,day,expected",
    [
        ("0.0.0", "0.1.0-dev-301226-1", date(2026, 12, 30), "0.1.0-dev-301226-1"),
        ("0.1.0-dev-301226-1", "0.1.0-dev-301226-1", date(2026, 12, 30), "0.1.0-dev-301226-2"),
        ("0.1.0-dev-301226-1", "0.1.0-dev-301226-2", date(2026, 12, 30), "0.1.0-dev-301226-2"),
        ("0.1.0-dev-301226-9", "0.1.0-dev-301226-9", date(2026, 12, 30), "0.1.0-dev-301226-10"),
        ("0.1.0-dev-311226-4", "0.1.0-dev-311226-5", date(2027, 1, 1), "0.1.0-dev-010127-1"),
    ],
)
def test_local_commit_number(head, current, day, expected):
    assert next_version(head, current, day) == expected


@pytest.mark.parametrize("current", ["0.1.0", "0.2.0-dev-301226-1", "0.1.0-dev-301226-0"])
def test_no_implicit_release_or_base_change(current):
    with pytest.raises(ValueError):
        next_version("0.1.0-dev-301226-1", current, date(2026, 12, 30))


@pytest.mark.parametrize("stale", ["manifest", "lock", "root_package"])
def test_ui_versions_are_checked_and_repaired_without_touching_dependencies(tmp_path, stale):
    version = "0.1.0-dev-301226-2"
    manifest = tmp_path / "package.json"
    lock = tmp_path / "package-lock.json"
    fields = {key: {"version": version} for key in ("manifest", "lock", "root_package")}
    fields[stale]["version"] = "0.0.0"
    packages = {"": fields["root_package"], "node_modules/example": {"version": "0.0.0"}}
    manifest.write_text(json.dumps(fields["manifest"]), encoding="utf-8")
    lock.write_text(json.dumps({**fields["lock"], "packages": packages}), encoding="utf-8")
    before = [path.read_bytes() for path in (manifest, lock)]
    with pytest.raises(SystemExit, match="expected root version"):
        sync_ui(tmp_path, version, check=True)
    assert before == [path.read_bytes() for path in (manifest, lock)]
    sync_ui(tmp_path, version, check=False)
    sync_ui(tmp_path, version, check=True)
    assert json.loads(manifest.read_bytes())["version"] == version
    data = json.loads(lock.read_bytes())
    assert data["version"] == data["packages"][""]["version"] == version
    assert data["packages"]["node_modules/example"]["version"] == "0.0.0"
