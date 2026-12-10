#!/usr/bin/env python3
"""Generate Android's wordmark and fonts from the website assets."""

from pathlib import Path
from xml.etree import ElementTree

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont


def build_android_brand():
    root = Path(__file__).resolve().parent.parent
    site = root / "site"
    android = root / "android/app/src/main"
    fonts = android / "res/font"
    licenses = android / "assets/licenses"
    fonts.mkdir(parents=True, exist_ok=True)
    licenses.mkdir(parents=True, exist_ok=True)

    for web_face, android_face, axes, license_name in (
        ("inter", "inter_light", {"wght": 300, "opsz": 22}, "Inter-OFL.txt"),
        ("mono", "jetbrains_mono_regular", {"wght": 400}, "JetBrainsMono-OFL.txt"),
    ):
        font = TTFont(site / f"fonts/{web_face}.woff2", recalcTimestamp=False)
        instantiateVariableFont(font, axes, inplace=True)
        font.flavor = None
        font.save(fonts / f"{android_face}.ttf")
        license_text = (site / "fonts" / license_name).read_text(encoding="utf-8")
        (licenses / license_name).write_text(
            "\n".join(line.rstrip() for line in license_text.splitlines()) + "\n",
            encoding="utf-8",
        )

    svg = ElementTree.parse(site / "logo.svg").getroot()
    _, _, width, height = svg.attrib["viewBox"].split()
    path = svg.find("{http://www.w3.org/2000/svg}path")
    wordmark = f"""<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="{22 * float(width) / float(height):.5f}dp" android:height="22dp"
    android:viewportWidth="{width}" android:viewportHeight="{height}">
    <path android:fillColor="{path.attrib['fill']}"
        android:pathData="{path.attrib['d']}" />
</vector>
"""
    (android / "res/drawable/wordmark.xml").write_text(wordmark, encoding="utf-8")


if __name__ == "__main__":
    build_android_brand()
