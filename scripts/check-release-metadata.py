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

# The stable AUR package must build and install exactly what massiveeq-git does.
def aur_shared(text, stable):
    text = re.sub(r"(?ms)^pkgver\(\) \{.*?^\}\n\n", "", text)
    text = re.sub(r"(?m)^(pkgname|pkgver|pkgrel|makedepends|provides|conflicts|source|sha256sums)=.*\n", "", text)
    if stable:
        text = text.replace('"$pkgname-$pkgver"', '"$pkgname"')
        text = re.sub(r"(?m)^  # The editor checks GitHub releases.*\n(  # that runs your AUR helper.*\n)?", "", text)
        text = re.sub(r"(?m)^  export MASSIVEEQ_UPDATE_CHANNEL=release\n", "", text)
    return text

stable = Path("packaging/aur/massiveeq/PKGBUILD").read_text()
if aur_shared(Path("PKGBUILD").read_text(), False) != aur_shared(stable, True):
    problems.append("packaging/aur/massiveeq/PKGBUILD differs from PKGBUILD beyond its source and version")
stable_version = re.search(r"(?m)^pkgver=(.+)$", stable)
if not stable_version or stable_version.group(1) != cargo_version:
    problems.append(f"packaging/aur/massiveeq/PKGBUILD pkgver is not Cargo.toml's {cargo_version}")

for line in problems:
    print(f"release metadata: {line}", file=sys.stderr)
sys.exit(1 if problems else 0)
