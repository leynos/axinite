"""Hold the `rust-toolchain` cadence reading to named accept and reject cases.

The estate moves nightly pins only to Thursday-dated nightlies, so the
`rust-toolchain` entry runs weekly on Thursday at 09:00 UTC with no cooldown,
while every other entry stays daily. Each case below breaks one thing, so a
failure is named after what it broke.

Run via ``make test-workflow-contracts``.
"""

from __future__ import annotations

import copy
import typing as typ

import pytest
from _dependabot_shape import THURSDAY_SCHEDULE, cadence_faults

if typ.TYPE_CHECKING:
    from collections.abc import Mapping


def _toolchain_entry() -> dict[str, object]:
    """Return a `rust-toolchain` entry on the approved schedule."""
    return {
        "package-ecosystem": "rust-toolchain",
        "directory": "/",
        "schedule": copy.deepcopy(THURSDAY_SCHEDULE),
    }


def test_the_approved_toolchain_entry_has_no_cadence_faults() -> None:
    """Weekly, Thursday, 09:00, Etc/UTC and no cooldown is accepted."""
    assert cadence_faults(_toolchain_entry()) == []


@pytest.mark.parametrize(
    ("key", "wrong"),
    [
        pytest.param("interval", "daily", id="daily"),
        pytest.param("day", "friday", id="wrong-day"),
        pytest.param("time", "01:00", id="wrong-time"),
        pytest.param("timezone", "Europe/London", id="wrong-timezone"),
    ],
)
def test_a_toolchain_entry_off_the_thursday_schedule_is_a_fault(
    key: str, wrong: str
) -> None:
    """Each schedule field is held to the approved value."""
    entry = _toolchain_entry()
    typ.cast("dict[str, object]", entry["schedule"])[key] = wrong
    faults = cadence_faults(entry)
    assert len(faults) == 1, f"expected one fault for {key}={wrong}; got {faults}"
    assert "schedule" in faults[0], f"the fault should name the schedule: {faults}"


def test_a_missing_schedule_is_a_toolchain_fault() -> None:
    """An entry with no schedule at all is not on the Thursday schedule."""
    entry = _toolchain_entry()
    del entry["schedule"]
    assert len(cadence_faults(entry)) == 1, "a missing schedule must be a fault"


def test_a_toolchain_cooldown_is_a_fault() -> None:
    """A cooldown would filter out the same-day nightly, so it is refused."""
    entry = _toolchain_entry()
    entry["cooldown"] = {"default-days": 7}
    faults = cadence_faults(entry)
    assert len(faults) == 1, f"a cooldown must be the one fault; got {faults}"
    assert "cooldown" in faults[0], f"the fault should name the cooldown: {faults}"


@pytest.mark.parametrize("ecosystem", ["cargo", "github-actions", "bun"])
def test_other_entries_stay_daily(ecosystem: str) -> None:
    """The Thursday schedule applies to the toolchain entry alone."""
    daily: Mapping[str, object] = {
        "package-ecosystem": ecosystem,
        "schedule": {"interval": "daily"},
    }
    weekly = {**daily, "schedule": copy.deepcopy(THURSDAY_SCHEDULE)}
    assert cadence_faults(daily) == [], f"{ecosystem} daily must be accepted"
    assert len(cadence_faults(weekly)) == 1, f"{ecosystem} weekly must be refused"
