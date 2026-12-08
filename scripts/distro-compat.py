#!/usr/bin/env python3
"""Render the site's Linux compatibility section and emit the CI test matrix."""

import argparse
from html import escape
import json
from pathlib import Path
import textwrap

ROOT = Path(__file__).resolve().parents[1]
STATUS = {
    "packaged": "Packaged via the AUR",
    "verified": "Verified from source",
    "testing": "Editor verification in progress",
}


def render_table(distros, families):
    rows = []
    for distro in distros:
        status = STATUS[distro["status"]]
        target = "linux" if distro["status"] == "packaged" else f"deps-{distro['family']}"
        rows.append(
            f'<tr><th scope="row">{escape(distro["name"])}</th>'
            f'<td><a href="#{escape(target)}">{escape(status)}</a></td></tr>'
        )
    lines = [
        "<table>",
        '  <thead><tr><th scope="col">Distribution</th><th scope="col">Status</th></tr></thead>',
        "  <tbody>",
        *(f"    {row}" for row in rows),
        "  </tbody>",
        "</table>",
    ]

    source_groups = {}
    for distro in distros:
        if distro["status"] != "packaged":
            source_groups.setdefault(distro["family"], []).append(distro["name"])
    for family, names in source_groups.items():
        group = families[family]
        command = f"sudo {group['install']}"
        wrapped = textwrap.wrap(f"{command} {group['packages']}", width=74, subsequent_indent="  ")
        command = " \\\n".join(wrapped)
        if family == "deb":
            command = "sudo apt-get update\n" + command
        lines.extend([
            f'<h4 id="deps-{escape(family)}">{escape(", ".join(names))}</h4>',
            f"<pre><code>{escape(command)}</code></pre>",
        ])
    return "\n".join(f"    {line}" for line in lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subcommands = parser.add_subparsers(dest="command", required=True)
    matrix = subcommands.add_parser("matrix")
    matrix.add_argument("--distro", default="")
    render = subcommands.add_parser("render")
    render.add_argument("site_dir", type=Path)
    args = parser.parse_args()

    data = json.loads((ROOT / "site" / "distros.json").read_text())
    distros, families = data["distros"], data["families"]
    if args.command == "matrix":
        include = [
            {**distro, **families[distro["family"]]}
            for distro in distros
            if not args.distro or distro["id"] == args.distro
        ]
        if not include:
            parser.error(f"unknown distro ID: {args.distro}")
        print(json.dumps({"include": include}, separators=(",", ":")))
        return

    path = args.site_dir / "guide.html"
    template = path.read_text()
    marker = "<!-- DISTRO COMPATIBILITY -->"
    if template.count(marker) != 1:
        parser.error(f"expected one distro compatibility marker in {path}")
    path.write_text(template.replace(marker, render_table(distros, families)))


if __name__ == "__main__":
    main()
