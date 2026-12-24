"""Assemble and publish the Arch playtest package using the existing OIDC policy."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.request import urlopen

import playtest

DEPENDENCIES = ('alsa-lib', 'systemd-libs', 'wayland', 'libxkbcommon', 'libx11', 'libxcursor',
                'libxi', 'libxrandr', 'vulkan-icd-loader', 'glibc', 'gcc-libs', 'python')


def version(tag):
    if not re.fullmatch(r'v\d+\.\d+\.\d+(?:-[a-zA-Z][a-zA-Z0-9.]*)?', tag):
        raise ValueError('Arch packages require a vMAJOR.MINOR.PATCH[-rcN] tag')
    return tag[1:].replace('-', '')


def package():
    pkgver = version(os.environ['RELEASE_TAG']) + '-1'
    stage = playtest.ROOT / 'build/arch'
    stage.mkdir(parents=True, exist_ok=False)
    playtest.download_content(stage / 'usr/share/ra2-rs/Game')
    engine = stage / 'usr/lib/ra2-rs/ra2-rs'
    engine.parent.mkdir(parents=True)
    shutil.copyfile(playtest.ROOT / 'dist/ra2-rs-linux-x86_64', engine)
    engine.chmod(0o755)
    launcher = stage / 'usr/bin/ra2-rs'
    launcher.parent.mkdir(parents=True)
    launcher.write_text((playtest.ROOT / 'tools/ci/arch-launcher.py').read_text().replace('@VERSION@', pkgver), encoding='utf-8')
    launcher.chmod(0o755)
    desktop = stage / 'usr/share/applications/ra2-rs.desktop'
    desktop.parent.mkdir(parents=True)
    desktop.write_text('[Desktop Entry]\nType=Application\nName=BobotArena2\nExec=ra2-rs\nTerminal=false\nCategories=Game;Simulation;\n', encoding='utf-8')
    license_path = stage / 'usr/share/licenses/ra2-rs/Ubuntu-LICENSE.txt'
    license_path.parent.mkdir(parents=True)
    shutil.copyfile(playtest.ROOT / 'assets/fonts/Ubuntu-LICENSE.txt', license_path)
    metadata = ['pkgname = ra2-rs', f'pkgver = {pkgver}', 'pkgdesc = BobotArena2 native playtest with game content',
                'arch = x86_64', f'builddate = {int(os.environ.get("SOURCE_DATE_EPOCH", "0"))}',
                f'size = {sum(p.stat().st_size for p in stage.rglob("*") if p.is_file())}',
                *[f'depend = {name}' for name in DEPENDENCIES]]
    (stage / '.PKGINFO').write_text('\n'.join(metadata) + '\n', encoding='utf-8')
    output = playtest.ROOT / f'dist/arch/ra2-rs-{pkgver}-x86_64.pkg.tar.zst'
    output.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(['bsdtar', '--uid', '0', '--gid', '0', '--uname', 'root', '--gname', 'root',
                    '--zstd', '-cf', str(output), '-C', str(stage), '.PKGINFO', 'usr'], check=True)
    print(output)


def remote_digest(url):
    import hashlib
    with urlopen(url, timeout=180) as response:
        return hashlib.file_digest(response, 'sha256').hexdigest()


def publish():
    pkgver = version(os.environ['RELEASE_TAG']) + '-1'
    path = playtest.ROOT / f'dist/arch/ra2-rs-{pkgver}-x86_64.pkg.tar.zst'
    server = 'https://repo.hexor.cy'
    url = f'{server}/repos/hexor-pacman/os/x86_64/{path.name}'
    token = playtest.oidc_token(server)
    if any(c in token for c in '\r\n"\\'):
        raise ValueError('Invalid deploy token')
    with tempfile.TemporaryDirectory() as temp:
        result = subprocess.run(['curl', '--config', '-', '--silent', '--show-error',
                                 '--retry', '4', '--connect-timeout', '30', '--max-time', '600',
                                 '--output', str(Path(temp) / 'response'), '--write-out', '%{http_code}',
                                 '--upload-file', str(path), url],
                                input=f'header = "Authorization: Bearer {token}"\n',
                                text=True, capture_output=True)
    if result.returncode or not (result.stdout.startswith('2') or result.stdout == '409'):
        raise RuntimeError(f'Pacman upload failed (curl {result.returncode}, HTTP {result.stdout})')
    if remote_digest(url) != playtest.digest(path):
        raise ValueError('Published package SHA-256 mismatch (immutable version conflict)')
    print(f'Published and verified {path.name}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=('package', 'publish'))
    args = parser.parse_args()
    {'package': package, 'publish': publish}[args.command]()
