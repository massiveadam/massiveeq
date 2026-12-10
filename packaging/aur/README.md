# AUR publishing

There are two AUR packages:

- **`massiveeq`** is the stable release. Its PKGBUILD lives in
  `packaging/aur/massiveeq/` and builds the GitHub tarball of the newest
  `vX.Y.Z` tag on `main`, with a checksum.
- **`massiveeq-git`** builds the latest `main`. Its PKGBUILD is the repository
  root `PKGBUILD`.

Both share the same build, check and package steps, dependencies and
`massiveeq.install`. `scripts/check-release-metadata.py` (run in CI) fails if
they drift apart, or if the stable `pkgver` doesn't match `Cargo.toml`.

Releases are tagged `vX.Y.Z`. Merge release branches with a merge commit or a
fast-forward, never a squash, so the tagged commit is in `main`'s history.

## Automatic updates

The `Sync AUR` GitHub Actions workflow runs after a successful `CI` push build
on `main`, once per package. It renders each package, regenerates `.SRCINFO`,
and compares the result with the live AUR repository.

- **`massiveeq`** is published when a new release tag is on `main`. Before the
  checksum is written, the GitHub tarball is unpacked and compared file by
  file with `git archive` of the same tag. Releases from before the editor's
  release update channel (1.2.0 and earlier) are skipped.
- **`massiveeq-git`** is only published when its packaging changes. The AUR
  guidelines ask not to commit mere `pkgver` bumps for VCS packages; AUR
  helpers rebuild it with `--devel` (for example `yay -Syu --devel`).

If a release is tagged after `main`'s CI already ran, run **Actions → Sync
AUR → Run workflow** on `main` with publishing enabled.

After an upgrade, `massiveeqd` and `massiveeq-tray` notice that their binaries
were replaced and restart themselves on the new version (the daemon waits until
no tone is playing; an open editor re-sends its live draft). The editor's header button turns into
**RESTART**. Its **UPDATE** state offers **Update now**, which runs the first
installed AUR helper (`paru`, `yay`, or `pikaur`) in a terminal. `massiveeq`
builds show it when a newer GitHub release exists; `massiveeq-git` builds show
it when GitHub `main` is ahead of the running build.

The publisher requires one repository secret:

1. Create a dedicated, unencrypted automation key. Do not reuse a personal SSH
   key:

   ```sh
   ssh-keygen -t ed25519 -C 'MassiveEQ AUR automation' \
     -f ~/.ssh/massiveeq_aur_actions -N ''
   ```

2. Add the contents of `~/.ssh/massiveeq_aur_actions.pub` to the **SSH Public
   Key** field in the `massiveadam` AUR account.
3. Add the private half to the GitHub repository as the Actions secret
   `AUR_SSH_PRIVATE_KEY`:

   ```sh
   gh secret set AUR_SSH_PRIVATE_KEY < ~/.ssh/massiveeq_aur_actions
   ```

The key is only loaded when a real packaging difference has been found. The
workflow verifies the AUR's published Ed25519 host-key fingerprint before it
connects. Revoke the dedicated key in the AUR account to immediately disable
automated publishing.

Use **Actions → Sync AUR → Run workflow** with publishing disabled to review a
dry run. Enable the `publish` option only to retry or deliberately force the
normal publish step from `main`.

The same comparison is available locally:

```sh
packaging/aur/sync.sh --dry-run
AUR_PACKAGE=massiveeq packaging/aur/sync.sh --dry-run
```

`packaging/aur/sync.sh --publish` performs a real push and therefore requires
working AUR SSH credentials. It never builds or uploads a binary package.

## Manual release checks

Before merging any packaging change that will trigger an AUR push:

1. Confirm that the official repositories do not provide the same package and
   that `massiveeq-git` is still maintained by the expected AUR account.
2. Review the complete AUR submission rules, package guidelines, Rust package
   guidelines, and VCS package guidelines.
3. Build and test the package in a clean, fully updated Arch environment.
4. Run `namcap PKGBUILD` and `namcap` on the resulting package archive; resolve
   every actionable error and warning.
5. Inspect the archive contents and dependency metadata.
6. Complete the playback, bypass/fail-open, live-edit, and hotplug hardware
   checks documented upstream.
7. Verify the repository `.SRCINFO` matches the final `PKGBUILD`:

```sh
makepkg --printsrcinfo > .SRCINFO
```

8. Review the exact workflow diff and commit history before pushing over SSH.
   Never upload built packages, binaries, or source archives.

Expected `namcap` exceptions must be reviewed rather than blindly suppressed.
`pipewire` supplies the `pw-dump` and `pw-metadata` commands used at runtime;
`wireplumber` supplies `wpctl` and the active session policy. Static analysis
cannot see those subprocess and service dependencies. A warning that the ELF
interpreter itself is an unused shared library is also a `namcap` false
positive. No other warnings or errors are accepted for publication.

The currently documented hardware coverage is Arch Linux x86_64 on niri with
Bluetooth A2DP and analog stereo outputs. Do not advertise GNOME, KDE Plasma,
surround, ARM, or other untested configurations as validated.
