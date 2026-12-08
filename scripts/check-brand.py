#!/usr/bin/env python3
"""Checks that the desktop, Android and site colours match design/tokens.json.

Run from the repository root. The site may use no colour outside the tokens
(an 8-digit hex is allowed when its first six digits are a token).
"""
import json
import re
import sys
from pathlib import Path

tokens = json.loads(Path("design/tokens.json").read_text())
display, paper = tokens["display"], tokens["paper"]
allowed = {v.upper() for v in list(display.values()) + list(paper.values())}
problems = []


def need(path, names, palette, fmt):
    text = Path(path).read_text().upper()
    for name in names:
        value = palette[name].lstrip("#").upper()
        if fmt.format(value) not in text:
            problems.append(f"{path}: missing {name} {palette[name]}")


need("crates/massiveeq/src/theme.rs",
     ["ground", "ink", "dim", "rule", "blue", "green", "red"], display, "0X{}")
need("crates/massiveeq/src/theme.rs", ["ink", "dim", "blue", "green", "red"], paper, "0X{}")
need("android/app/src/main/java/io/github/massiveadam/massiveeq/ui/Theme.kt",
     ["ground", "surface", "raised", "edge", "ink", "dim", "blue", "green", "red"], display, "0XFF{}")

css = Path("site/style.css").read_text()
for match in re.findall(r"#[0-9A-Fa-f]{3,8}\b", css):
    if match.upper()[:7] not in allowed:
        problems.append(f"site/style.css: {match} is not a brand token")
for name in display:
    if display[name].upper() not in css.upper():
        problems.append(f"site/style.css: missing {name} {display[name]}")

for line in problems:
    print(f"brand: {line}", file=sys.stderr)
sys.exit(1 if problems else 0)
