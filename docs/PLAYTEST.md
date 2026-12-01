# Playtest installers

Every pushed tag builds a Windows x64 per-user installer and an Apple
Silicon DMG in `.github/workflows/playtest.yml`. The engine reports its Cargo
version; the package build ID identifies the commit and workflow run, allowing
arbitrary test tags without editing Cargo.toml. Each job builds, packages, tests and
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

Files appear under:

```text
<repository>/ra2-rs/playtest/playtest-<commit>-<run_id>-<run_attempt>/windows-x86_64/ra2-rs-...-setup.exe
<repository>/ra2-rs/playtest/playtest-<commit>-<run_id>-<run_attempt>/windows-x86_64/SHA256SUMS
<repository>/ra2-rs/playtest/playtest-<commit>-<run_id>-<run_attempt>/macos-arm64/ra2-rs-....dmg
<repository>/ra2-rs/playtest/playtest-<commit>-<run_id>-<run_attempt>/macos-arm64/SHA256SUMS
```

Reruns use a new directory. A failed platform does not prevent the other platform
from publishing; there is no shared `latest` pointer. Missing configuration fails
the playtest job before compilation. The content URL and checksum are already
configured; uploading installers requires the server-side OIDC setup above.

## Installation

Windows installs the engine and content into
`%LOCALAPPDATA%\Programs\ra2-rs-playtest`, with a Start menu shortcut and an
uninstaller. Existing Teams files survive upgrades and uninstall. Other packaged
content is refreshed on upgrade. User-created files are not explicitly deleted.

On macOS, drag `ra2-rs.app` to Applications. The app includes all content and
copies it on first launch to
`~/Library/Application Support/ra2-rs/playtest/<build-id>` so teams and settings
are writable outside the signed application. Each build has independent local
game data. Removing the app does not delete this data. The build is ad-hoc signed,
not Apple Developer ID signed or notarized; macOS may require approval through
Privacy & Security to open a downloaded build. Only Apple Silicon is built,
matching the current supported macOS release target.

CI validates the engine version, tests a silent Windows install/uninstall and
verifies the DMG and app signature. A graphical game launch with rendering and
multiplayer still needs testing on real Windows and Mac machines.
