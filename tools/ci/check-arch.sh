#!/usr/bin/env bash
set -euo pipefail
pacman -Syu --noconfirm --needed python
pacman -U --noconfirm dist/arch/*.pkg.tar.zst
test -f /usr/share/ra2-rs/Game/RA2.cfz
test -f /usr/share/ra2-rs/Game/Components.cfz
test -f /usr/share/applications/ra2-rs.desktop
useradd --create-home arch-check
cd /tmp
runuser -u arch-check -- ra2-rs --version
runuser -u arch-check -- python - <<'PY'
from pathlib import Path
import runpy
launcher = runpy.run_path('/usr/bin/ra2-rs')
game = launcher['prepare'](launcher['SOURCE'], Path.home() / '.local/share/ra2-rs', launcher['VERSION'])
for name in ('RA2.cfz', 'Components.cfz', 'Events.txt', 'Teams/Teams.txt'):
    assert (game / name).is_file(), name
for name in launcher['MUTABLE']:
    test = game / name / '.write-check'
    test.write_text('writable')
    test.unlink()
PY
# Exercise the installed launcher and engine argument parsing without a GPU.
set +e
runuser -u arch-check -- ra2-rs --config /nonexistent-ra2-config > /tmp/arch-launch.log 2>&1
status=$?
set -e
cat /tmp/arch-launch.log
test "$status" = 1
grep -F '/nonexistent-ra2-config' /tmp/arch-launch.log
test -f /home/arch-check/.local/share/ra2-rs/user/Teams/Teams.txt
pacman -R --noconfirm ra2-rs
test -f /home/arch-check/.local/share/ra2-rs/user/Teams/Teams.txt
