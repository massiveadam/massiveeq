# MassiveEQ brand

A black instrument display, white lettering, and three signal colours: blue, red and green. `tokens.json` holds the exact values and what each colour means. The desktop (`crates/massiveeq/src/theme.rs`), Android (`ui/Theme.kt`) and the site (`site/style.css`) must use them; CI runs `scripts/check-brand.py`. The macOS app should read the same values.

Use the website as the visual reference for app navigation and controls. The
Android drawer and editor toolbar use the site's monochrome borders,
light Inter headings, and JetBrains Mono labels. Signal colours still
identify audio and status in the app.

| Mark | File |
|---|---|
| Wordmark (MASSIVE) | `crates/massiveeq/assets/wordmark.svg` |
| Monogram (M) | `crates/massiveeq/assets/monogram.svg` |
| App icon | `packaging/org.massiveeq.MassiveEQ.svg` |
| Site logo (the wordmark in display white) | `site/logo.svg` |
| MASSIVE<sup>EQ</sup>, M_EQ and M<sup>EQ</sup> lockups, dark and light | `brand/lockup-*.svg` |
| Meter tile | `brand/tile-eq.svg` |

Lettering is DotGothic16 and appears only in the marks, which are drawn as paths. Text is Inter in light and regular weights; labels, figures and numbers are JetBrains Mono in small capitals. The site stays black and white; the signal colours belong to the app. All three are under the SIL Open Font License (`fonts/`). To rebuild the lockups and the site's web-font subsets:

```sh
pip install fonttools brotli  # writes design/brand, site/logo.svg and site/fonts/inter.woff2
python design/build_brand.py DotGothic16-Regular.ttf 'Inter[opsz,wght].ttf' 'JetBrainsMono[wght].ttf'
```

The source fonts come from [google/fonts](https://github.com/google/fonts) (`ofl/dotgothic16`, `ofl/inter`, `ofl/jetbrainsmono`).
To refresh the Android wordmark and fonts from the checked-in website
assets, run `python design/build_android_brand.py`.

## Share card and icon PNGs

`design/share/card.html` is the 1200 x 630 link preview (`site/og.png`).
`design/share/render.sh` renders it with headless Chrome, along with the site's
touch and manifest icons (from `design/share/icon-square.svg`, the app icon
without its rounded corners) and the F-Droid listing icon
(`fastlane/metadata/android/en-US/images/icon.png`, 512 px, from
`packaging/org.massiveeq.MassiveEQ.svg`). Run it again after changing the
wordmark, the app icon or the hero screenshot.
