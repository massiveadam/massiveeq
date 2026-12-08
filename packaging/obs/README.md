# Open Build Service packages

MassiveEQ's Fedora, openSUSE, Debian and Ubuntu packages are built on the
[Open Build Service](https://build.opensuse.org) (OBS). OBS builds each
package in a clean copy of the distro against that distro's own libraries,
signs it, and serves a repository that updates through `dnf`, `zypper` or
`apt`.

| File | Use |
|---|---|
| `massiveeq.spec` | Fedora and openSUSE |
| `debian/` | Debian and Ubuntu, packed as `debian.tar.xz` with a generated `massiveeq.dsc` |
| `project.xml`, `package.xml` | OBS project and package settings, including the distro list |
| `../install-files.sh` | Installs the same files as the AUR `PKGBUILD` |
| `../../scripts/obs-source.sh` | Builds the sources: a tarball with vendored crates, so OBS builds offline |
| `../../scripts/obs-test-build.sh` | Builds and installs a package in a clean container |

## Versions

Versions follow the AUR package: `1.0.0` on a `v1.0.0` tag, and
`1.0.0+git75.ga1fccdc` for later commits on `main`. A new tag sorts above
the snapshots before it.

## Workflow

**OBS packages** (`.github/workflows/obs.yml`):

- On pull requests that touch packaging, it builds and installs the package
  on every distro in `project.xml`.
- After CI passes on `main`, it repeats those builds and then commits the
  sources to OBS, which rebuilds and publishes them.

Publishing needs the `OBS_USERNAME` and `OBS_PASSWORD` repository secrets.
The optional `OBS_PROJECT` variable sets the project, which defaults to
`home:<user>:massiveeq`. Without the secrets, publishing is skipped.

## Rust versions

MassiveEQ needs Rust 1.92 or later. Fedora, openSUSE and Ubuntu 26.04 ship
it. Debian 13's `rustc` is 1.85, so the Debian build depends on `cargo-web`
and `rustc-web` (1.96), Debian's newer toolchain for Firefox and Chromium.

## Adding a distro

1. Add a `<repository>` to `project.xml`. Use the build-target names that OBS
   lists for its distribution projects.
2. Add the matching container to the `test-build` matrix in `obs.yml`.
3. Add install steps to `site/guide.html` once the repository has published.
