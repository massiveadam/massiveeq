#!/usr/bin/env python3
"""Checks that release metadata agrees across platforms.

Run from the repository root. Exits non-zero with one line per problem.
"""
import re
import sys
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

problems = []

cargo_version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
releases = ET.parse("packaging/org.massiveeq.MassiveEQ.metainfo.xml").getroot().find("releases")
metainfo_version = releases[0].get("version") if releases is not None and len(releases) else None
if metainfo_version != cargo_version:
    problems.append(
        f"Cargo.toml version {cargo_version} has no matching newest <release> in the metainfo "
        f"(newest is {metainfo_version})"
    )

gradle = Path("android/app/build.gradle.kts").read_text()
code = re.search(r"versionCode\s*=\s*(\d+)", gradle)
name = re.search(r'versionName\s*=\s*"([^"]+)"', gradle)
if not code or not name:
    problems.append("android/app/build.gradle.kts: versionCode or versionName not found")
else:
    changelog = Path(f"fastlane/metadata/android/en-US/changelogs/{code.group(1)}.txt")
    if not changelog.is_file():
        problems.append(f"{changelog} is missing for Android {name.group(1)} (versionCode {code.group(1)})")
    elif len(changelog.read_bytes()) > 500:
        problems.append(f"{changelog} is over F-Droid's 500-byte limit")

for line in problems:
    print(f"release metadata: {line}", file=sys.stderr)
sys.exit(1 if problems else 0)
