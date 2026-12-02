#!/usr/bin/env python3
"""Select an available iPhone for an iOS major or the latest installed runtime.

A booted device is preferred first (it needs no boot or settle); among the
rest the newest iPhone generation is preferred, then the lexicographic and
UDID tie-breaks (Issue #256: measured against the oldest-generation
preference that was in effect before).
"""

import json
import re
import sys


def generation(name):
    """The iPhone generation from its display name, or 0 without a digit.

    "iPhone 16 Pro" is generation 16; names without a leading digit (such as
    "iPhone SE (3rd generation)") count as generation 0, so they keep the
    lowest preference, where lexicographic ordering did before.
    """
    match = re.match(r"iPhone (\d+)", name)
    return int(match.group(1)) if match else 0


def select_device(devices, major):
    latest = major == "latest"
    if major and not latest:
        if not major.isascii() or not major.isdecimal() or int(major) < 1:
            raise ValueError("IOS_SIMULATOR_MAJOR_VERSION must be a positive integer or latest")
    candidates = []
    for runtime, entries in devices.items():
        match = re.fullmatch(r"com\.apple\.CoreSimulator\.SimRuntime\.iOS-(\d+(?:-\d+)*)", runtime)
        if not match:
            continue
        version = tuple(int(part) for part in match[1].split("-"))
        if major and not latest and version[0] != int(major):
            continue
        for device in entries:
            if device.get("isAvailable") and device["name"].startswith("iPhone"):
                candidates.append(
                    (version, device["state"] != "Booted", -generation(device["name"]),
                     device["name"], device["udid"], device["state"], runtime))
    if not candidates:
        raise ValueError(f"no available iPhone simulator for iOS {major or 'any'}")
    if latest:
        newest = max(candidate[0] for candidate in candidates)
        candidates = [candidate for candidate in candidates if candidate[0] == newest]
    # A fixed generation uses its oldest available runtime; latest uses its
    # newest. Within it: a booted device first (no boot, no settle), then the
    # newest generation, then the lexicographic and UDID tie-breaks.
    _, _, _, _, udid, state, runtime = min(candidates)
    return udid, state, runtime


if __name__ == "__main__":
    try:
        print("\t".join(select_device(json.load(sys.stdin)["devices"], sys.argv[1])))
    except (ValueError, KeyError, IndexError) as error:
        sys.exit(str(error))
