# Fedora, openSUSE, Debian and Ubuntu packages

GitHub Actions builds each package in a clean container of its distro,
installs it and checks the installed files. **Cloudsmith** then serves those
exact files as signed repositories that update through `dnf`, `zypper` or
`apt`.

The same sources can also go to the [Open Build Service](https://build.opensuse.org)
(OBS), which rebuilds them against each distro's own updates. That step waits
for OBS credentials. OBS paused new accounts in December 2026 while openSUSE
moved to SUSE ID logins.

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

**Linux packages** (`.github/workflows/linux-packages.yml`):

- On pull requests that touch packaging, it builds and installs the package
  on every distro in its matrix.
- After CI passes on `main`, it repeats those builds and publishes:
  - **Cloudsmith** gets the tested `.rpm` and `.deb` files. This needs the
    `CLOUDSMITH_API_KEY` secret. The optional `CLOUDSMITH_OWNER` and
    `CLOUDSMITH_REPO` variables default to `massiveadam/massiveeq`. The
    matrix's `cloudsmith` field sets each package's distro and release on
    Cloudsmith.
  - **OBS** gets the sources. This needs the `OBS_USERNAME` and
    `OBS_PASSWORD` secrets. The optional `OBS_PROJECT` variable defaults to
    `home:<user>:massiveeq`.

Each publish step is skipped while its secrets are missing.

## Rust versions

MassiveEQ needs Rust 1.92 or later. Fedora, openSUSE and Ubuntu 26.04 ship
it. Debian 13's `rustc` is 1.85, so the Debian build depends on `cargo-web`
and `rustc-web` (1.96), Debian's newer toolchain for Firefox and Chromium.

## Adding a distro

1. Add the container to the `test-build` matrix in `linux-packages.yml`, with
   its Cloudsmith distro and release.
2. Add a `<repository>` to `project.xml`. Use the build-target names that OBS
   lists for its distribution projects.
3. Add install steps to `site/guide.html` once the repository has published.
