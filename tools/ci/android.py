"""Fetch verified content, check a signed APK and publish it to OpenArtifact for F-Droid."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
from urllib.parse import quote, urlsplit
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = "cy.hexor.ra2rs"
# Same raw repository as the desktop playtests, under a path the android publisher may write.
PREFIX = "ra2-rs/android"


def _playtest():
    spec = importlib.util.spec_from_file_location("playtest", ROOT / "tools/ci/playtest.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def package_for(version):
    """Release candidates are a separate app so F-Droid lists them apart from stable builds."""
    return PACKAGE + (".rc" if "-rc" in version else "")


def pointer_for(version):
    return "latest-rc.json" if "-rc" in version else "latest.json"


def version_name(tag):
    match = re.fullmatch(
        r"v((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-rc[1-9][0-9]*)?)", tag)
    if not match:
        raise ValueError("Expected a vMAJOR.MINOR.PATCH[-rcN] release tag")
    return match[1]


def version_code(version):
    """Monotonic: 0.1.0-rc6 < 0.1.0-rc7 < 0.1.0 < 0.1.1-rc1 (a stable build sorts after its rcs)."""
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-rc(\d+))?", version)
    if not match:
        raise ValueError(f"Unexpected version: {version}")
    major, minor, patch = (int(match[i]) for i in (1, 2, 3))
    candidate = int(match[4]) if match[4] else 999
    if major > 1 or minor > 999 or patch > 999 or candidate > 999:
        raise ValueError("Version is outside the Android versionCode range")
    code = ((major * 1000 + minor) * 1000 + patch) * 1000 + candidate
    if code >= 2**31:
        raise ValueError("versionCode overflow")
    return code


def cargo_version():
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    return re.search(r'^version = "([^"]+)"\s*$', text, re.M)[1]


def fetch_content(destination):
    """Download the pinned content ZIP (the same one the desktop installers use)."""
    playtest = _playtest()
    url = os.environ["PLAYTEST_CONTENT_URL"]
    checksum = os.environ["PLAYTEST_CONTENT_SHA256"].lower()
    if urlsplit(url).scheme != "https" or not re.fullmatch(r"[0-9a-f]{64}", checksum):
        raise ValueError("Set an HTTPS content URL and its SHA-256")
    destination = Path(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    with urlopen(url, timeout=180) as response, destination.open("wb") as output:
        if urlsplit(response.url).scheme != "https":
            raise ValueError("Content download redirected away from HTTPS")
        shutil.copyfileobj(response, output)
    if playtest.digest(destination) != checksum:
        raise ValueError("Content archive SHA-256 mismatch")


def sdk_tool(name):
    home = Path(os.environ["ANDROID_HOME"])
    tools = sorted((home / "build-tools").iterdir(),
                   key=lambda p: [int(x) for x in re.findall(r"\d+", p.name)])
    for suffix in ("", ".exe", ".bat"):
        if (tools[-1] / (name + suffix)).exists():
            return str(tools[-1] / (name + suffix))
    raise FileNotFoundError(name)


def signer(apk):
    certs = subprocess.check_output([sdk_tool("apksigner"), "verify", "--print-certs", str(apk)],
                                    text=True, errors="replace")
    # Older build-tools print "Signer #1", newer ones "V3.0 Signer"; v2 and v3 may both be listed.
    found = sorted({f.lower() for f in re.findall(
        r"^(?:Signer #\d+|V\d(?:\.\d)? Signer:?) certificate SHA-256 digest: ([\da-fA-F]+)$", certs, re.M)})
    if len(found) != 1:
        raise ValueError("Expected exactly one APK signer")
    return found[0]


def verify(apk, tag):
    version = version_name(tag)
    if version != cargo_version():
        raise ValueError(f"Tag {tag} does not match the Cargo version {cargo_version()}")
    badging = subprocess.check_output([sdk_tool("aapt"), "dump", "badging", str(apk)],
                                      text=True, errors="replace")
    manifest = re.search(
        r"^package: name='([^']+)' versionCode='(\d+)' versionName='([^']+)'", badging, re.M)
    expected = (package_for(version), str(version_code(version)), version)
    if not manifest or manifest.groups() != expected:
        raise ValueError(f"Unexpected APK identity {manifest and manifest.groups()}, expected {expected}")
    if "arm64-v8a" not in badging:
        raise ValueError("The APK has no arm64-v8a library")
    wanted = os.environ.get("ANDROID_SIGNER_SHA256", "").lower()
    found = signer(apk)
    if wanted and found != wanted:
        raise ValueError("The APK is signed with an unexpected key")
    print(f"{apk.name}: {package_for(version)} {version} ({version_code(version)}) signed by {found}")
    return version, found


def put_replaceable(path, url, token):
    """latest.json is the only mutable object; every other file is immutable."""
    if any(c in token for c in '\r\n"\\'):
        raise ValueError("Invalid deploy token")
    result = subprocess.run([
        "curl", "--config", "-", "--http1.1", "--silent", "--show-error", "--fail-with-body",
        "--retry", "4", "--retry-all-errors", "--retry-delay", "3", "--connect-timeout", "30",
        "--max-time", "120", "--header", "Content-Type: application/json",
        "--upload-file", str(path), url,
    ], input=f'header = "Authorization: Bearer {token}"\n', text=True, capture_output=True)
    if result.returncode:
        detail = (result.stderr + "\n" + result.stdout).replace(token, "[masked]")
        raise RuntimeError(f"Upload failed for {path.name}: {detail[:2000]}")


def publish(apk, tag):
    playtest = _playtest()
    version, found = verify(apk, tag)
    base = os.environ["ANDROID_REPOSITORY_URL"].rstrip("/")
    parts = urlsplit(base)
    if parts.scheme != "https" or not parts.netloc or parts.query or parts.fragment or parts.username:
        raise ValueError("Expected an HTTPS OpenArtifact raw repository URL")
    name = f"ra2-rs-android-{version}-arm64-v8a.apk"
    stage = ROOT / "dist/android"
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(parents=True)
    staged = stage / name
    shutil.copy2(apk, staged)
    checksum = playtest.digest(staged)
    directory = f"{base}/{PREFIX}/{quote(tag)}"
    release = {
        "packageName": package_for(version), "version": version, "versionCode": version_code(version),
        "tag": tag, "file": name, "url": f"{directory}/{quote(name)}",
        "size": staged.stat().st_size, "sha256": checksum, "signerSha256": found,
        "commit": os.environ.get("GITHUB_SHA"),
    }
    (stage / "release.json").write_text(
        json.dumps(release, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    (stage / "SHA256SUMS").write_text(f"{checksum}  {name}\n", encoding="utf-8")
    token = playtest.oidc_token(f"{parts.scheme}://{parts.netloc}")
    for path in (staged, stage / "release.json", stage / "SHA256SUMS"):
        playtest.upload(path, f"{directory}/{quote(path.name)}", token)
        print(f"Published {path.name}")
    playtest.add_to_bundle(base, token, version, {
        f"{PREFIX}/{tag}/{path.name}": path for path in (staged, stage / "release.json", stage / "SHA256SUMS")})
    # The F-Droid publisher polls this pointer; move it only once the APK is in place.
    pointer = pointer_for(version)
    put_replaceable(stage / "release.json", f"{base}/{PREFIX}/{pointer}", token)
    print(f"Updated {pointer}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    fetch = commands.add_parser("content")
    fetch.add_argument("output", type=Path)
    for name in ("verify", "publish"):
        command = commands.add_parser(name)
        command.add_argument("apk", type=Path)
        command.add_argument("tag")
    args = parser.parse_args()
    if args.command == "content":
        fetch_content(args.output)
    elif args.command == "verify":
        verify(args.apk, args.tag)
    else:
        publish(args.apk, args.tag)
