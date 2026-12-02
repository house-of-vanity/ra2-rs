# BobotArena2 playtest installers

Release tags (`vMAJOR.MINOR.PATCH`, optionally `-alphaN`, `-betaN` or `-rcN`)
build a Windows x64 per-user installer and an Apple Silicon DMG in
`.github/workflows/playtest.yml`. Use increasing versions, for example
`v0.1.0-rc3`, `v0.1.0-rc4`, then `v0.1.0`. The tag supplies the package version;
the engine still reports its Cargo version. Each job builds, packages, tests and
uploads on the same runner. It uses no Actions artifacts, caches, GitHub Release
uploads or package attestations for the content or installers. The existing
`release.yml` continues to publish standalone engine binaries separately.

## Content archive

Create a content-only ZIP from an installed game using Python 3.11 or newer:

```powershell
python tools/ci/playtest.py archive D:\RA2-rs\RobotArena2 D:\RA2-rs\ra2-playtest-content.zip
```

The ZIP has game files at its root, with no enclosing directory. It retains
AI, arenas, components, textures, music, sounds, UI, tutorials, team definitions
and robots, plus CFZ files and event schedules. Existing Teams and Robot Designs
are included, so choose the source installation accordingly. Original Windows
executables and DLLs, DirectX, GameSpy, the old Python runtime/scripts, old
settings, source-control metadata and temporary files are omitted. Source game
files are never modified. The command refuses to overwrite an existing ZIP and
writes a `.zip.sha256` sidecar after checking every ZIP member's CRC.

The workflow defaults to the uploaded [content archive](https://repo.hexor.cy/repos/raw/binaries/ra2-rs-assets.zip/ra2-playtest-content.zip)
with SHA-256 `09548f304935172a7459165856511a500278da65c302ba7ada7d983be1f50ce7`.
You can override the URL and checksum together using the settings below. Store
signed or authenticated URLs in the secret. CI checks the archive SHA-256 before extraction and rejects
unexpected paths, symlinks, duplicate names and original executable files.

## Configuration

Create a GitHub Actions environment named `playtest`. Configure its allowed
deployment tags as all tags (or restrict to your chosen test tag pattern) and add:

| Kind | Name | Value |
| --- | --- | --- |
| Optional secret | `PLAYTEST_CONTENT_URL` | Override the default direct HTTPS URL of the ZIP |
| Optional variable | `PLAYTEST_CONTENT_SHA256` | Override the default SHA-256 when replacing the archive |
| Optional variable | `PLAYTEST_REPOSITORY_URL` | Defaults to `https://repo.hexor.cy/repos/raw/binaries` |

Installers are stored in the existing raw repository `binaries`, under
`ra2-rs/playtest/`. Download access follows that repository's permissions;
OIDC controls upload access. Unlike the
central `arch_repo` publisher, this workflow uploads directly with the raw PUT
API and verifies the returned SHA-256; it does not depend on GitHub Releases.

### One-time OIDC setup

1. Use the existing **raw hosted** repository `binaries`; no new repository is needed.
2. With the `oa` CLI authenticated as an OpenArtifact administrator on your own
   machine, apply the included manifest:

   ```sh
   export OA_SERVER=https://repo.hexor.cy
   oa diff -f tools/ci/openartifact-playtest.yaml
   oa apply -f tools/ci/openartifact-playtest.yaml
   ```

   `oa diff` exits 2 when there are proposed changes. The manifest creates the
   service account `ra2-playtest-publisher`, grants it read/write only to
   `ra2-rs/playtest/` paths in `binaries`, and creates the trust policy
   `github-ra2-playtest-publish`. All five conditions must match: repository
   `house-of-vanity/ra2-rs`, a tag ref, this exact workflow at a tag, environment
   `playtest`, and event `push`. There is no dependency on the default OIDC `sub`
   format. If the GitHub repository is renamed, update both repository claims.
3. In GitHub, create the Actions environment `playtest`, allowing tag deployments.
   No repository token secret is required. Remove `PLAYTEST_REPOSITORY_TOKEN`
   if it was created earlier. No change to GitHub's OIDC subject settings is needed.
4. Commit/push the workflow changes before pushing the next test tag. A local
   change alone does not install a workflow on GitHub.

The job has `id-token: write` and requests a GitHub ID token with audience
`https://repo.hexor.cy` immediately before uploading. It exchanges that token at
`/api/v1/auth/oidc/exchange` for a 15-minute deploy token. Both tokens are masked
in logs and kept only in the publishing process. There is no static-token fallback.
The central `Publish OpenArtifact packages` workflow is not part of this flow:
it imports GitHub Releases, whereas these full-content installers are never
uploaded there.

Official references: [CI OIDC](https://openartifact.github.io/latest/integrations/ci)
and [declarative manifests](https://openartifact.github.io/latest/integrations/declarative).

## Release layout and reuse

Files use the same layout for every release and platform:

```text
<repository>/ra2-rs/playtest/v0.1.0-rc3/windows-x86_64/ra2-rs-0.1.0-rc3-windows-x86_64-setup.exe
<repository>/ra2-rs/playtest/v0.1.0-rc3/macos-arm64/ra2-rs-0.1.0-rc3-macos-arm64.dmg
```

Each platform directory also contains `release.json` and `SHA256SUMS`.
The metadata records the version, tag, platform, source commit, CI run and attempt,
and content checksum. The same metadata is installed beside the Windows engine
and included in the macOS app's `Contents/Resources/Game` directory. Windows
also displays the release version in installer properties. Hashes and run IDs
remain available for diagnosis without making download names longer.

For other projects, reuse the layout
`<project>/<channel>/<tag>/<platform>/<project>-<version>-<platform>.<format>`:
keep version parsing in one function, validate before compiling, record provenance
in the package, generate checksums, and publish through scoped OIDC permissions.
The `playtest` channel stays under the existing permission prefix; no server policy
change or migration is required. Old download URLs continue to work.

Published version URLs are immutable: identical bytes are accepted on retry;
different bytes at an existing URL fail before upload. A rebuilt installer or
changed provenance requires a new version tag. Do not move or reuse release tags.
There is no mutable `latest` pointer. Each platform publishes independently;
`SHA256SUMS` is uploaded last, after the installer and metadata. Consumers
should verify all listed files and their checksums.

## Installation

The installed application is named **BobotArena2** in Windows search, macOS
Finder/Spotlight and the Arch desktop menu. Package names, application IDs and
user-data paths remain stable for upgrades.

Windows installs the engine and content into
`%LOCALAPPDATA%\Programs\ra2-rs-playtest`, with a `BobotArena2` Start menu shortcut and an
uninstaller. Existing Teams files survive upgrades and uninstall. Other packaged
content is refreshed on upgrade. User-created files are not explicitly deleted.

On macOS, drag `BobotArena2.app` to Applications. The app includes all content and
copies it on first launch to
`~/Library/Application Support/ra2-rs/playtest/<tag>` so teams and settings
are writable outside the signed application. Each build has independent local
game data. Removing the app does not delete this data. The build is ad-hoc signed,
not Apple Developer ID signed or notarized; macOS may require approval through
Privacy & Security to open a downloaded build. Only Apple Silicon is built,
matching the current supported macOS release target.

CI validates the engine version, tests a silent Windows install/uninstall and
verifies the DMG and app signature. A graphical game launch with rendering and
multiplayer still needs testing on real Windows and Mac machines.
