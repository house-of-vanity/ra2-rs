# Arch Linux playtest package

`playtest.yml` builds `ra2-rs-VERSION-1-x86_64.pkg.tar.zst` on `v*` tags.
The tag must match the Cargo package version, including prerelease suffixes.
It uses the Ubuntu 22.04 Linux build, the existing SHA-256-pinned content ZIP,
and `bsdtar`/`zstd`, following Tsunagi's packaging approach.

The package installs the engine in `/usr/lib/ra2-rs`, content in
`/usr/share/ra2-rs/Game`, and a **BobotArena2** desktop entry and `/usr/bin/ra2-rs` launcher.
The launcher creates a writable copy per package version under
`${XDG_DATA_HOME:-$HOME/.local/share}/ra2-rs/versions`. AI, teams, robot designs,
custom textures and `.ra2-rs` settings share persistent directories in `user/`.
New immutable assets are copied on upgrades; user data survives uninstalling.
Old version directories are retained. `--help` and `--version` need no copying.
CLI options, including explicit `--game-dir`, are forwarded to the engine.

CI installs the package in Arch Linux, checks the installed engine, prepares
and writes user data as an unprivileged user, checks launcher argument handling,
and verifies that uninstalling preserves user data. It does not render a GUI.

Publication uses `github-ra2-playtest-publish`, environment `playtest`, audience
`https://repo.hexor.cy`, and the existing `ra2-playtest-publisher` identity.
Apply the additional PermissionTarget in `openartifact-playtest.yaml` to allow
PUTs to `hexor-pacman/os/x86_64/ra2-rs-*.pkg.tar.zst`. No new secret is needed.
The workflow verifies downloaded package SHA-256, including HTTP 409 retries;
a changed package needs a new tag/version rather than replacing old bytes.

With `hexor-pacman` configured, install using `sudo pacman -Syu ra2-rs`.
