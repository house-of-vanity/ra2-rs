"""Content packaging invariants; no game installation or network required."""
import os
import contextlib
import io
import json
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile
from urllib.error import HTTPError

import playtest


def add_to_bundle(*args, repository_id=None):
    """Run add_to_bundle with a fixed token and an environment independent of the CI runner's."""
    with patch.dict(os.environ), patch.object(playtest, "oidc_token", return_value="token") as token,             contextlib.redirect_stdout(io.StringIO()):
        for name in ("BUNDLE_REPOSITORY_ID", "BUNDLE_NAME", "BUNDLE_OIDC_POLICY"):
            os.environ.pop(name, None)
        if repository_id:
            os.environ["BUNDLE_REPOSITORY_ID"] = repository_id
        playtest.add_to_bundle(*args)
    return token


class ContentTests(unittest.TestCase):
    def test_release_tags_are_portable_versions(self):
        for tag in ("v0.1.0", "v1.2.3-rc2", "v1.2.3-beta1", "v1.2.3-alpha4"):
            self.assertEqual(playtest.release_version(tag), tag[1:])
        for tag in ("../bad", "test", "v01.2.3", "v1.2", "v1.2.3-rc0", "v1.2.3/evil"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                playtest.release_version(tag)

    def test_windows_package_records_version_and_provenance(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "dist").mkdir()
            (root / "dist/ra2-rs-windows-x86_64.exe").write_bytes(b"engine")
            def content(destination):
                destination.mkdir(parents=True)
            with patch.object(playtest, "ROOT", root), patch.object(playtest, "download_content", side_effect=content), patch.object(playtest.subprocess, "run") as run, patch.dict(os.environ, GITHUB_SHA="abc123"):
                playtest.package("windows-x86_64", "v0.1.0-rc3")
            metadata = root / "dist/playtest/release.json"
            self.assertEqual(json.loads(metadata.read_text())["version"], "0.1.0-rc3")
            self.assertEqual(json.loads(metadata.read_text())["commit"], "abc123")
            self.assertEqual(metadata.read_bytes(), (root / "build/playtest/Game/release.json").read_bytes())
            self.assertIn("/DReleaseVersion=0.1.0-rc3", run.call_args.args[0])
            self.assertIn("release.json", (root / "dist/playtest/SHA256SUMS").read_text())

    def test_publication_uses_version_path_and_checksums_last(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            dist = root / "dist/playtest"
            dist.mkdir(parents=True)
            for name in ("SHA256SUMS", "release.json", "ra2-rs-0.1.0-rc3-windows-x86_64-setup.exe"):
                (dist / name).write_bytes(b"fixture")
            with patch.object(playtest, "ROOT", root), patch.dict(os.environ, PLAYTEST_REPOSITORY_URL="https://example.test/repos/raw/binaries"), patch.object(playtest, "oidc_token", return_value="token"), patch.object(playtest, "upload") as upload, patch.object(playtest, "add_to_bundle") as bundle:
                playtest.publish("v0.1.0-rc3", "windows-x86_64")
            self.assertEqual(bundle.call_args.args[1], "0.1.0-rc3")
            self.assertEqual(len(bundle.call_args.args[2]), 3)
            urls = [call.args[1] for call in upload.call_args_list]
            self.assertTrue(all("/ra2-rs/playtest/v0.1.0-rc3/windows-x86_64/" in url for url in urls))
            self.assertTrue(urls[-1].endswith("/SHA256SUMS"))

    def test_files_are_grouped_into_one_draft_bundle(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "setup.exe"
            path.write_bytes(b"fixture")
            replies = [(200, {"repositories": [{"name": "binaries", "id": "repo-id"}]}),
                       (201, {}), (201, {"items": []})]
            with patch.object(playtest, "api_json", side_effect=replies) as api:
                token = add_to_bundle("https://example.test/repos/raw/binaries", "0.1.0-rc3",
                                       {"ra2-rs/playtest/v0.1.0-rc3/windows-x86_64/setup.exe": path})
            calls = [(c.args[0], c.args[1]) for c in api.call_args_list]
            self.assertEqual(calls, [
                ("GET", "https://example.test/api/v1/repositories"),
                ("POST", "https://example.test/api/v1/bundles"),
                ("POST", "https://example.test/api/v1/bundles/BobotArena2/0.1.0-rc3/items")])
            item = api.call_args_list[2].args[3]["items"][0]
            self.assertEqual(item["source_repo_id"], "repo-id")
            self.assertEqual(item["sha256"], playtest.digest(path))
            self.assertEqual(item["size_bytes"], 7)
            self.assertFalse(any("seal" in c[1] for c in calls))
            self.assertEqual(token.call_args.args, ("https://example.test", "github-ra2-bundle-publish"))

    def test_repository_id_can_come_from_the_environment(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "a"
            path.write_bytes(b"x")
            with patch.object(playtest, "api_json", side_effect=[(201, {}), (201, {"items": []})]) as api:
                add_to_bundle("https://example.test/repos/raw/binaries", "1.0.0", {"p": path},
                              repository_id="fixed-id")
            self.assertEqual([c.args[0] for c in api.call_args_list], ["POST", "POST"])
            self.assertEqual(api.call_args_list[1].args[3]["items"][0]["source_repo_id"], "fixed-id")

    def test_existing_bundle_is_reused_and_failures_only_warn(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "a"
            path.write_bytes(b"x")
            replies = [(200, {"repositories": [{"name": "binaries", "id": "r"}]}),
                       (409, {"code": "conflict"}), (201, {"items": []})]
            with patch.object(playtest, "api_json", side_effect=replies) as api:
                add_to_bundle("https://example.test/repos/raw/binaries", "1.0.0", {"p": path})
            self.assertEqual(api.call_count, 3)
            with patch.object(playtest, "api_json", side_effect=OSError("down")):
                add_to_bundle("https://example.test/repos/raw/binaries", "1.0.0", {"p": path})
            output = io.StringIO()
            with patch.object(playtest, "oidc_token", side_effect=OSError("no token")),                     contextlib.redirect_stdout(output):
                playtest.add_to_bundle("https://example.test/repos/raw/binaries", "1.0.0", {"p": path})
            # Never fails the release; the annotation is asserted without reaching the CI log.
            self.assertIn("::warning::Release bundle was not updated: no token", output.getvalue())

    def test_existing_release_is_immutable(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "setup.exe"
            path.write_bytes(b"fixture")
            with patch.object(playtest, "urlopen", return_value=io.BytesIO(b"fixture")), patch.object(playtest.subprocess, "run") as run:
                playtest.upload(path, "https://example.test/setup.exe", "token")
                run.assert_not_called()
            with patch.object(playtest, "urlopen", return_value=io.BytesIO(b"different")), patch.object(playtest.subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "different bytes"):
                    playtest.upload(path, "https://example.test/setup.exe", "token")
                run.assert_not_called()

    def test_bundle_can_be_assembled_without_premature_signature(self):
        spec = importlib.util.spec_from_file_location("desktop", playtest.ROOT / "tools/package-desktop.py")
        desktop = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(desktop)
        with tempfile.TemporaryDirectory() as temp:
            binary = Path(temp) / "ra2-rs"
            binary.write_bytes(b"fixture")
            with patch.object(desktop.subprocess, "check_output", return_value="ra2-rs 0.1.0-rc2"), patch.object(desktop.subprocess, "run") as run:
                app = desktop.macos_bundle(binary, sign=False)
                self.assertTrue((app / "Contents/Info.plist").is_file())
                run.assert_not_called()

    def test_upload_streams_with_retry_and_checks_checksum(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "setup.exe"
            path.write_bytes(b"fixture")
            result = type("Result", (), {"returncode": 0, "stdout": json.dumps({"sha256": playtest.digest(path)})})()
            with patch.object(playtest, "urlopen", side_effect=HTTPError("https://example.test/setup.exe", 404, "Missing", {}, None)), patch.object(playtest.subprocess, "run", return_value=result) as run:
                playtest.upload(path, "https://example.test/setup.exe", "private-token")
                args = run.call_args.args[0]
                self.assertNotIn("private-token", " ".join(args))
                self.assertIn("--upload-file", args)
                self.assertIn("--retry-all-errors", args)
                self.assertNotIn("--location", args)
                self.assertIn("private-token", run.call_args.kwargs["input"])
            result.stdout = json.dumps({"sha256": "0" * 64})
            with patch.object(playtest, "urlopen", side_effect=HTTPError("https://example.test/setup.exe", 404, "Missing", {}, None)), patch.object(playtest.subprocess, "run", return_value=result):
                with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                    playtest.upload(path, "https://example.test/setup.exe", "private-token")

    def test_oidc_exchange_uses_matching_audience_and_policy(self):
        calls = []
        def respond(request, timeout):
            calls.append(request)
            return io.BytesIO(json.dumps({"value": "test-jwt"} if len(calls) == 1 else {"access_token": "test-deploy-token"}).encode())
        env = {
            "ACTIONS_ID_TOKEN_REQUEST_URL": "https://example.test/id?api-version=1",
            "ACTIONS_ID_TOKEN_REQUEST_TOKEN": "test-request-token",
            "PLAYTEST_OIDC_POLICY": "github-ra2-playtest-publish",
        }
        with patch.dict(os.environ, env), patch.object(playtest, "urlopen", side_effect=respond), patch("builtins.print") as output:
            self.assertEqual(playtest.oidc_token("https://repo.hexor.cy"), "test-deploy-token")
        self.assertTrue(calls[0].full_url.endswith("&audience=https%3A%2F%2Frepo.hexor.cy"))
        self.assertEqual(calls[0].get_header("Authorization"), "Bearer test-request-token")
        self.assertEqual(calls[1].full_url, "https://repo.hexor.cy/api/v1/auth/oidc/exchange")
        self.assertEqual(json.loads(calls[1].data), {"policy": env["PLAYTEST_OIDC_POLICY"], "token": "test-jwt"})
        self.assertEqual([call.args[0] for call in output.call_args_list], ["::add-mask::test-jwt", "::add-mask::test-deploy-token"])

    def test_content_archive_and_exclusions(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "game"
            root.mkdir()
            for name in ("Components.cfz", "RA2.cfz", "Events.txt", "Teams/Teams.txt", "AI/Teams.txt", "UI/menu.gib", "Arenas/test.map", "Components/test.gmf", "Robot Arena 2.exe", "python22.dll", "DirectX81/setup.exe", "Scripts/Main.py", "ra2.cfg", "Teams/old.bak"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"fixture")
            output = Path(temp) / "content.zip"
            playtest.archive(root, output)
            with zipfile.ZipFile(output) as bundle:
                names = set(bundle.namelist())
                self.assertIn("Teams/Teams.txt", names)
                self.assertIn("UI/menu.gib", names)
                self.assertTrue(all(playtest.allowed(name) for name in names))
                self.assertFalse(any(name.endswith((".exe", ".dll", ".bak", ".cfg", ".py")) for name in names))
            self.assertEqual(playtest.digest(output), output.with_suffix(".zip.sha256").read_text().split()[0])
            with self.assertRaises(FileExistsError):
                playtest.archive(root, output)
            self.assertTrue((root / "Robot Arena 2.exe").is_file())

    def test_reject_unsafe_and_unexpected_members(self):
        for name in ("../RA2.cfz", "/UI/test", "UI/../../test", "UI/a.exe", "UI/a.DLL", "UI/C:/test", "UI\\test", "DirectX81/test", "Scripts/Main.py", "UI/.hidden", "UI/a:stream"):
            with self.subTest(name=name):
                self.assertFalse(playtest.allowed(name))

    def test_wrong_checksum_does_not_extract(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / "content.zip"
            with zipfile.ZipFile(archive, "w") as bundle:
                bundle.writestr("RA2.cfz", b"test")
            class Response:
                url = "https://example.test/content.zip"
                def __enter__(self):
                    self.stream = archive.open("rb")
                    return self
                def read(self, size):
                    return self.stream.read(size)
                def __exit__(self, *args):
                    self.stream.close()
            target = Path(temp) / "extracted"
            with patch.dict(os.environ, PLAYTEST_CONTENT_URL=Response.url, PLAYTEST_CONTENT_SHA256="0" * 64), patch.object(playtest, "urlopen", return_value=Response()):
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    playtest.download_content(target)
            self.assertEqual(list(target.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
