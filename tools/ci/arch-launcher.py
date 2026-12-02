#!/usr/bin/python
"""Prepare writable game data without modifying the system installation."""
import fcntl
import os
from pathlib import Path
import shutil
import tempfile

SOURCE = Path('/usr/share/ra2-rs/Game')
ENGINE = '/usr/lib/ra2-rs/ra2-rs'
VERSION = '@VERSION@'
MUTABLE = ('AI', 'Teams', 'Robot Designs', 'Custom Textures', '.ra2-rs')


def prepare(source, home, version):
    home.mkdir(parents=True, exist_ok=True)
    game = home / 'versions' / version
    with (home / '.prepare.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not game.exists():
            game.parent.mkdir(exist_ok=True)
            with tempfile.TemporaryDirectory(dir=game.parent) as temp:
                staged = Path(temp) / 'Game'
                shutil.copytree(source, staged)
                shared = home / 'user'
                shared.mkdir(exist_ok=True)
                for name in MUTABLE:
                    initial = staged / name
                    destination = shared / name
                    if not destination.exists():
                        if initial.exists():
                            shutil.copytree(initial, destination)
                        else:
                            destination.mkdir()
                    if initial.exists():
                        shutil.rmtree(initial)
                    initial.symlink_to(destination, target_is_directory=True)
                staged.rename(game)
    return game


if __name__ == '__main__':
    import sys
    if any(arg in ('--help', '-h', '--version', '--font-license') for arg in sys.argv[1:]):
        os.execv(ENGINE, [ENGINE, *sys.argv[1:]])
    data = Path(os.environ.get('XDG_DATA_HOME') or Path.home() / '.local/share')
    if not data.is_absolute():
        data = Path.home() / '.local/share'
    game = prepare(SOURCE, data / 'ra2-rs', VERSION)
    os.execv(ENGINE, [ENGINE, '--game-dir', str(game), *sys.argv[1:]])
