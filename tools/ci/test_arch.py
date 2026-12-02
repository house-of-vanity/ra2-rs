"""Arch launcher upgrade and publication invariants, without game assets/network."""
import importlib.util
import os
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

import arch

spec = importlib.util.spec_from_file_location('arch_launcher', Path(__file__).with_name('arch-launcher.py'))
launcher = importlib.util.module_from_spec(spec)
if os.name == 'nt':
    # Windows cannot exercise flock; Linux CI uses the real implementation.
    sys.modules.setdefault('fcntl', types.SimpleNamespace(flock=lambda *args: None, LOCK_EX=2))
spec.loader.exec_module(launcher)


class ArchTests(unittest.TestCase):
    def test_package_contains_engine_content_launcher_and_dependencies(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'dist').mkdir()
            (root / 'dist/ra2-rs-linux-x86_64').write_bytes(b'engine')
            (root / 'tools/ci').mkdir(parents=True)
            (root / 'tools/ci/arch-launcher.py').write_text("VERSION = '@VERSION@'\n")
            (root / 'assets/fonts').mkdir(parents=True)
            (root / 'assets/fonts/Ubuntu-LICENSE.txt').write_text('font license')
            def content(destination):
                destination.mkdir(parents=True)
                (destination / 'RA2.cfz').write_bytes(b'content')
            with patch.dict(os.environ, RELEASE_TAG='v0.1.0-rc2'), \
                 patch.object(arch.playtest, 'ROOT', root), \
                 patch.object(arch.playtest, 'download_content', side_effect=content), \
                 patch.object(arch.subprocess, 'run') as command:
                arch.package()
            stage = root / 'build/arch'
            self.assertEqual((stage / 'usr/lib/ra2-rs/ra2-rs').read_bytes(), b'engine')
            self.assertEqual((stage / 'usr/share/ra2-rs/Game/RA2.cfz').read_bytes(), b'content')
            self.assertIn('0.1.0rc2-1', (stage / 'usr/bin/ra2-rs').read_text())
            metadata = (stage / '.PKGINFO').read_text()
            self.assertIn('pkgver = 0.1.0rc2-1', metadata)
            for dependency in arch.DEPENDENCIES:
                self.assertIn(f'depend = {dependency}\n', metadata)
            self.assertIn('--zstd', command.call_args.args[0])

    def test_version_orders_rc_before_stable_and_rejects_paths(self):
        self.assertEqual(arch.version('v0.1.0-rc2'), '0.1.0rc2')
        self.assertEqual(arch.version('v0.1.0'), '0.1.0')
        for value in ('../bad', 'v1.0', 'v1.0.0-2', 'v1.0.0/evil'):
            with self.assertRaises(ValueError):
                arch.version(value)

    @unittest.skipIf(os.name == 'nt', 'Requires POSIX symlinks and flock; exercised on Linux CI')
    def test_upgrade_refreshes_assets_and_preserves_user_files(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / 'source'
            source.mkdir()
            (source / 'RA2.cfz').write_text('old assets')
            (source / 'Teams').mkdir()
            (source / 'Teams/Teams.txt').write_text('initial team')
            first = launcher.prepare(source, root / 'home', '1.0rc1-1')
            (first / 'Teams/Teams.txt').write_text('my team')
            (first / '.ra2-rs/settings.ron').write_text('my settings')
            (source / 'RA2.cfz').write_text('new assets')
            second = launcher.prepare(source, root / 'home', '1.0-1')
            self.assertEqual((second / 'RA2.cfz').read_text(), 'new assets')
            self.assertEqual((second / 'Teams/Teams.txt').read_text(), 'my team')
            self.assertEqual((second / '.ra2-rs/settings.ron').read_text(), 'my settings')
            self.assertEqual(launcher.prepare(source, root / 'home', '1.0-1'), second)
            self.assertEqual((source / 'Teams/Teams.txt').read_text(), 'initial team')

    def test_conflict_requires_matching_remote_bytes(self):
        result = types.SimpleNamespace(returncode=0, stdout='409')
        env = {'RELEASE_TAG': 'v0.1.0-rc2'}
        with patch.dict(os.environ, env), patch.object(arch.playtest, 'oidc_token', return_value='token'), \
             patch.object(arch.subprocess, 'run', return_value=result), \
             patch.object(arch.playtest, 'digest', return_value='a'), \
             patch.object(arch, 'remote_digest', return_value='a'):
            arch.publish()
            with patch.object(arch, 'remote_digest', return_value='b'):
                with self.assertRaisesRegex(ValueError, 'immutable version conflict'):
                    arch.publish()
            result.stdout = '403'
            with self.assertRaisesRegex(RuntimeError, 'HTTP 403'):
                arch.publish()


if __name__ == '__main__':
    unittest.main()
