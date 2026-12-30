# SPDX-License-Identifier: MIT OR Apache-2.0
from datetime import date

import pytest

from tools.prepare_dev_version import next_version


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
