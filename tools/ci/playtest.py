"""Build content-only ZIPs, package private playtests and upload directly to OpenArtifact."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tempfile
from urllib.error import HTTPError
from urllib.parse import quote, urlsplit
from urllib.request import Request, urlopen
import zipfile

ROOT = Path(__file__).resolve().parents[2]
DIRECTORIES = (
    "AI", "Arenas", "Components", "Custom Textures", "Music", "Robot Designs",
    "Sounds", "Teams", "Texture Library", "Tutorials", "UI",
)
FILES = ("Components.cfz", "RA2.cfz", "Events.txt", "Events_2Player.txt", "max_sphere.gmf", "ReadMe.txt")
JUNK = {".exe", ".dll", ".com", ".bat", ".cmd", ".msi", ".cab", ".pyc", ".scc", ".bak", ".tmp", ".log", ".url"}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def validate(root):
    for name in ("Components.cfz", "RA2.cfz", "Events.txt", "Teams/Teams.txt", "AI/Teams.txt"):
        if not (root / name).is_file():
            raise ValueError(f"Missing game content: {name}")
    for name in ("UI", "Components", "Arenas"):
        if not (root / name).is_dir():
            raise ValueError(f"Missing game directory: {name}")


def allowed(name):
    path = PurePosixPath(name)
    return (
        bool(path.parts) and not path.is_absolute()
        and all(p not in (".", "..") and ":" not in p and not p.startswith(".") for p in path.parts)
        and "\\" not in name
        and (path.parts[0] in DIRECTORIES or name in FILES)
        and path.suffix.lower() not in JUNK
        and path.name.lower() not in {"thumbs.db", "desktop.ini"}
    )


def archive(source, output):
    source, output = source.resolve(), output.resolve()
    validate(source)
    if output.is_relative_to(source):
        raise ValueError("Write the archive outside the game directory")
    output.parent.mkdir(parents=True, exist_ok=True)
    files = sorted(p for p in source.rglob("*") if p.is_file() and allowed(p.relative_to(source).as_posix()))
    if any(p.is_symlink() or not p.resolve().is_relative_to(source) for p in files):
        raise ValueError("Symlinks are not allowed in game content")
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as bundle:
        for path in files:
            bundle.write(path, path.relative_to(source).as_posix())
    with zipfile.ZipFile(output) as bundle:
        if bundle.testzip() is not None:
            raise ValueError("Archive integrity check failed")
    checksum = digest(output)
    output.with_suffix(output.suffix + ".sha256").write_text(f"{checksum}  {output.name}\n", encoding="utf-8")
    print(f"{output}\n{len(files)} files, {output.stat().st_size} bytes\nSHA256 {checksum}")


def download_content(destination):
    url = os.environ["PLAYTEST_CONTENT_URL"]
    checksum = os.environ["PLAYTEST_CONTENT_SHA256"].lower()
    if urlsplit(url).scheme != "https" or not re.fullmatch(r"[0-9a-f]{64}", checksum):
        raise ValueError("Set an HTTPS content URL and its SHA-256")
    destination.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory() as temp:
        archive_path = Path(temp) / "content.zip"
        # Never log the URL: it may contain a private download credential.
        with urlopen(url, timeout=180) as response, archive_path.open("wb") as output:
            if urlsplit(response.url).scheme != "https":
                raise ValueError("Content download redirected away from HTTPS")
            shutil.copyfileobj(response, output)
        if digest(archive_path) != checksum:
            raise ValueError("Content archive SHA-256 mismatch")
        with zipfile.ZipFile(archive_path) as bundle:
            seen = set()
            for entry in bundle.infolist():
                name = entry.filename.rstrip("/")
                if not allowed(name) or stat.S_ISLNK(entry.external_attr >> 16):
                    raise ValueError("Unexpected or unsafe entry in content archive")
                key = name.casefold()
                if key in seen:
                    raise ValueError("Duplicate content archive entry")
                seen.add(key)
                bundle.extract(entry, destination)
    validate(destination)


def release_version(tag):
    """Use a portable, ordered release tag as the public package identity."""
    if not re.fullmatch(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:alpha|beta|rc)[1-9][0-9]*)?", tag):
        raise ValueError("Expected vMAJOR.MINOR.PATCH[-alphaN|-betaN|-rcN] release tag")
    return tag[1:]


def package(platform, build):
    version = release_version(build)
    if platform not in ("windows-x86_64", "macos-arm64"):
        raise ValueError("Invalid package platform")
    stage = ROOT / "build/playtest"
    stage.mkdir(parents=True, exist_ok=False)
    game = stage / "Game"
    download_content(game)
    dist = ROOT / "dist/playtest"
    dist.mkdir(parents=True, exist_ok=True)
    metadata = json.dumps({
        "project": "ra2-rs", "version": version, "tag": build, "platform": platform,
        "commit": os.environ.get("GITHUB_SHA"),
        "run_id": os.environ.get("GITHUB_RUN_ID"),
        "run_attempt": os.environ.get("GITHUB_RUN_ATTEMPT"),
        "content_sha256": os.environ.get("PLAYTEST_CONTENT_SHA256"),
    }, indent=2, sort_keys=True) + "\n"
    (game / "release.json").write_text(metadata, encoding="utf-8")
    (dist / "release.json").write_text(metadata, encoding="utf-8")
    if platform == "windows-x86_64":
        shutil.copy2(ROOT / "dist/ra2-rs-windows-x86_64.exe", game / "ra2-rs.exe")
        compiler = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / "Inno Setup 6/ISCC.exe"
        subprocess.run([str(compiler), f"/DReleaseVersion={version}", f"/DGameDir={game}", f"/O{dist}", str(ROOT / "tools/ci/playtest.iss")], check=True)
    else:
        spec = importlib.util.spec_from_file_location("desktop", ROOT / "tools/package-desktop.py")
        desktop = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(desktop)
        binary = stage / "ra2-rs"
        shutil.copy2(ROOT / "dist/ra2-rs-macos-arm64", binary)
        binary.chmod(0o755)
        # Assemble the final layout before signing. Signing the engine as the
        # main executable first would bind its signature to the app Info.plist.
        app = desktop.macos_bundle(binary, sign=False)
        shutil.move(str(game), app / "Contents/Resources/Game")
        launcher = app / "Contents/MacOS/ra2-rs"
        launcher.rename(launcher.with_name("ra2-rs-engine"))
        launcher.write_text(
            '#!/bin/sh\nset -eu\n'
            'contents=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)\n'
            f'data="$HOME/Library/Application Support/ra2-rs/playtest/{build}"\n'
            'if [ ! -f "$data/.ready" ]; then\n'
            '  mkdir -p "$data"\n'
            '  ditto "$contents/Resources/Game" "$data"\n'
            '  touch "$data/.ready"\nfi\n'
            'exec "$contents/MacOS/ra2-rs-engine" --game-dir "$data" "$@"\n', encoding="utf-8")
        launcher.chmod(0o755)
        subprocess.run(["codesign", "--force", "--sign", "-", "--identifier",
                        "cy.hexor.ra2-rs.engine", str(launcher.with_name("ra2-rs-engine"))], check=True)
        subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        image = stage / "image"
        image.mkdir()
        shutil.move(str(app), image / app.name)
        (image / "Applications").symlink_to("/Applications")
        subprocess.run(["hdiutil", "create", "-volname", "BobotArena2", "-srcfolder", str(image), "-format", "UDZO", str(dist / f"ra2-rs-{version}-macos-arm64.dmg")], check=True)
        subprocess.run(["hdiutil", "verify", str(dist / f"ra2-rs-{version}-macos-arm64.dmg")], check=True)
    files = sorted(dist.iterdir())
    (dist / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.name}\n" for p in files), encoding="utf-8")


def oidc_token(server, policy=None):
    request_url = os.environ["ACTIONS_ID_TOKEN_REQUEST_URL"]
    separator = "&" if "?" in request_url else "?"
    request = Request(request_url + separator + "audience=" + quote(server, safe=""), headers={
        "Authorization": "Bearer " + os.environ["ACTIONS_ID_TOKEN_REQUEST_TOKEN"],
    })
    with urlopen(request, timeout=30) as response:
        jwt = json.load(response)["value"]
    print("::add-mask::" + jwt, flush=True)
    payload = json.dumps({"policy": policy or os.environ["PLAYTEST_OIDC_POLICY"], "token": jwt}).encode()
    request = Request(server + "/api/v1/auth/oidc/exchange", data=payload,
                      headers={"Content-Type": "application/json"})
    with urlopen(request, timeout=30) as response:
        token = json.load(response)["access_token"]
    print("::add-mask::" + token, flush=True)
    return token


def upload(path, url, token):
    # curl streams large files using native transport and retries broken
    # connections. Expect lets a proxy reject an upload before we send its body,
    # preserving the actual HTTP error (e.g. 413) instead of a Windows TLS reset.
    # Pass credentials over stdin rather than exposing them in process arguments.
    if any(c in token for c in '\r\n"\\'):
        raise ValueError("Invalid deploy token")
    # Versioned URLs are immutable. Retry identical bytes, reject replacement.
    request = Request(url, headers={"Authorization": "Bearer " + token})
    try:
        with urlopen(request, timeout=180) as response:
            existing = hashlib.file_digest(response, "sha256").hexdigest()
    except HTTPError as error:
        error.close()
        if error.code != 404:
            raise
    else:
        if existing != digest(path):
            raise ValueError(f"Release already exists with different bytes: {path.name}; publish a new version")
        return
    result = subprocess.run([
        "curl", "--config", "-", "--http1.1", "--silent", "--show-error",
        "--fail-with-body", "--retry", "4", "--retry-all-errors",
        "--retry-delay", "3", "--connect-timeout", "30", "--max-time", "600",
        "--header", "Expect: 100-continue", "--header", "Content-Type: application/octet-stream",
        "--upload-file", str(path), url,
    ], input=f'header = "Authorization: Bearer {token}"\n', text=True, capture_output=True)
    if result.returncode:
        detail = (result.stderr + "\n" + result.stdout).replace(token, "[masked]")
        raise RuntimeError(f"Upload failed for {path.name}: {detail[:2000]}")
    if json.loads(result.stdout).get("sha256") != digest(path):
        raise ValueError("OpenArtifact upload checksum mismatch")


def api_json(method, url, token, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = Request(url, data=data, method=method, headers={
        "Authorization": "Bearer " + token, "Content-Type": "application/json"})
    try:
        with urlopen(request, timeout=60) as response:
            return response.status, json.load(response)
    except HTTPError as error:
        try:
            return error.code, json.load(error)
        finally:
            error.close()


def add_to_bundle(base, version, files):
    """Group published files into one OpenArtifact release bundle named after the product.

    `files` maps repository paths (as served below `base`) to local files. Adding is idempotent,
    so every platform job can contribute to the same draft bundle. The bundle stays a draft:
    sealing it (optionally with a GPG signature) is a deliberate maintainer step. A grouping
    problem never fails a release whose files are already published, so it only warns.

    The bundle is written by one dedicated principal (OIDC policy github-ra2-bundle-publish) for
    every workflow, because bundles are authorized per owner and several jobs share one bundle.
    """
    try:
        parts = urlsplit(base)
        token = oidc_token(f"{parts.scheme}://{parts.netloc}",
                           os.environ.get("BUNDLE_OIDC_POLICY", "github-ra2-bundle-publish"))
        api = f"{parts.scheme}://{parts.netloc}/api/v1"
        repository = PurePosixPath(parts.path).name
        name = os.environ.get("BUNDLE_NAME", "BobotArena2")
        # The API addresses bundle sources by UUID. A CI token sees only the repositories it has
        # been granted, so the id may have to come from the environment instead of the listing.
        repository_id = os.environ.get("BUNDLE_REPOSITORY_ID", "").strip()
        if not repository_id:
            status, listing = api_json("GET", f"{api}/repositories", token)
            visible = listing.get("repositories", []) if isinstance(listing, dict) else []
            found = [r["id"] for r in visible if r.get("name") == repository]
            if status != 200 or len(found) != 1:
                names = ", ".join(r.get("name", "?") for r in visible) or "none"
                raise RuntimeError(f"cannot resolve repository {repository} (HTTP {status}, visible: {names}); "
                                   "set BUNDLE_REPOSITORY_ID")
            repository_id = found[0]
        status, created = api_json("POST", f"{api}/bundles", token, {"name": name, "version": version})
        if status not in (200, 201, 409):
            raise RuntimeError(f"cannot create bundle: HTTP {status} {created}")
        items = [{"source_repo_id": repository_id, "artifact_path": path, "sha256": digest(local),
                  "size_bytes": local.stat().st_size} for path, local in sorted(files.items())]
        status, answer = api_json("POST", f"{api}/bundles/{quote(name)}/{quote(version)}/items", token, {"items": items})
        if status != 201:
            raise RuntimeError(f"cannot add files to bundle {name} {version}: HTTP {status} {answer}")
        print(f"Added {len(items)} files to bundle {name} {version}")
    except Exception as error:
        print(f"::warning::Release bundle was not updated: {error}", flush=True)


def publish(build, platform):
    base = os.environ["PLAYTEST_REPOSITORY_URL"].rstrip("/")
    parts = urlsplit(base)
    if parts.scheme != "https" or not parts.netloc or parts.query or parts.fragment or parts.username:
        raise ValueError("Expected an HTTPS OpenArtifact raw repository URL")
    release_version(build)
    if platform not in ("windows-x86_64", "macos-arm64"):
        raise ValueError("Invalid publication path")
    token = oidc_token(f"{parts.scheme}://{parts.netloc}")
    # Publish checksums last, after all files they describe.
    published = {}
    for path in sorted((ROOT / "dist/playtest").iterdir(), key=lambda p: (p.name == "SHA256SUMS", p.name)):
        url = f"{base}/ra2-rs/playtest/{quote(build)}/{platform}/{quote(path.name)}"
        upload(path, url, token)
        published[f"ra2-rs/playtest/{build}/{platform}/{path.name}"] = path
        print(f"Published {path.name}")
    add_to_bundle(base, release_version(build), published)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    create = commands.add_parser("archive")
    create.add_argument("source", type=Path)
    create.add_argument("output", type=Path)
    for name in ("package", "publish"):
        command = commands.add_parser(name)
        command.add_argument("platform", choices=("windows-x86_64", "macos-arm64"))
        command.add_argument("build")
    args = parser.parse_args()
    if args.command == "archive":
        archive(args.source, args.output)
    elif args.command == "package":
        package(args.platform, args.build)
    else:
        publish(args.build, args.platform)
