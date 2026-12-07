#!/usr/bin/env python3
"""Verify a sealed GPUI bundle, then explicitly promote it to rolling Latest."""
import argparse
from datetime import date
import hashlib
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import tempfile

from check_windows_gui import GUI_SUBSYSTEM, windows_subsystem

REPO = "rteats/mpei-lite-win"
ASSET = "MPEI-Lite-Win.exe"
FILES = (ASSET, "update.json.sig", "update.json")  # Manifest goes live last.
LIMITS = dict(zip(FILES, (64 * 1024 * 1024, 64, 16 * 1024)))
VERSION = r"[0-9]{4}\.[0-9]{2}\.[0-9]{2}\.[1-9][0-9]{0,18}"
HEX_COMMIT = r"[a-f0-9]{40}"
HEX_PUBLIC = r"[a-f0-9]{64}"
SPKI = bytes.fromhex("302a300506032b6570032100")


def release_version(value):
    if not re.fullmatch(VERSION, value):
        raise ValueError("Invalid Moscow release version")
    y, m, d, seq = map(int, value.split("."))
    return date(y, m, d), seq


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def verified_snapshot(source, staging, version, commit, public_key, openssl):
    release_version(version)
    if not re.fullmatch(HEX_COMMIT, commit) or not re.fullmatch(HEX_PUBLIC, public_key):
        raise ValueError("Expected the pinned source commit and Ed25519 public key")
    files = {}
    for name in FILES:
        with (source / name).open("rb") as file:
            data = file.read(LIMITS[name] + 1)
        if not data or len(data) > LIMITS[name] or (name.endswith(".sig") and len(data) != 64):
            raise ValueError(f"Invalid length for {name}")
        files[name] = staging / name
        files[name].write_bytes(data)
    der = staging / "public.der"
    der.write_bytes(SPKI + bytes.fromhex(public_key))
    subprocess.run([openssl, "pkeyutl", "-verify", "-rawin", "-pubin",
                    "-keyform", "DER", "-inkey", der, "-in", files["update.json"],
                    "-sigfile", files["update.json.sig"]], check=True, stdout=subprocess.DEVNULL)
    exe = files[ASSET].read_bytes()
    expected = dict(schema=1, version=version, commit=commit, asset=ASSET,
                    platform="windows-x64", size=len(exe), sha256=digest(exe)[7:])
    def unique_fields(pairs):
        values = dict(pairs)
        if len(values) != len(pairs):
            raise ValueError("Signed manifest contains duplicate fields")
        return values

    manifest = json.loads(files["update.json"].read_bytes(), object_pairs_hook=unique_fields)
    # Canonical sealing emits JSON integers, not booleans or floats.
    if manifest != expected or any(type(manifest[k]) is not int for k in ("schema", "size")):
        raise ValueError("Signed manifest does not describe this Windows executable")
    identity = f"MPEI-GPUI-RELEASE:{version}:{commit}:{public_key}:END".encode()
    if identity not in exe or windows_subsystem(BytesIO(exe)) != GUI_SUBSYSTEM:
        raise ValueError("Not the expected GPUI Windows GUI x64 build")
    return files


class GitHub:
    def call(self, method, path, *, fields=None, upload=None):
        args = ["gh", "api", "--method", method, path]
        if upload:
            args += ["--header", "Content-Type: application/octet-stream", "--input", str(upload)]
        for key, value in (fields or {}).items():
            if isinstance(value, bool):
                args += ["--field", f"{key}={str(value).lower()}"]
            else:
                args += ["--raw-field", f"{key}={value}"]
        result = subprocess.run(args, check=True, stdout=subprocess.PIPE)
        return json.loads(result.stdout) if result.stdout else None


def publish(api, version, commit, files, retain_starter=False):
    """Promote one already-verified snapshot; rerun the same input after a lost response."""
    requested = release_version(version)
    if not re.fullmatch(HEX_COMMIT, commit) or set(files) != set(FILES):
        raise ValueError("Missing sealed asset or invalid source commit")
    hashes = {name: digest(path.read_bytes()) for name, path in files.items()}
    repo = f"repos/{REPO}"
    releases = f"{repo}/releases"
    tag_ref = f"{repo}/git/ref/tags/latest"

    def require_main():
        if api.call("GET", f"{repo}/git/ref/heads/main")["object"]["sha"] != commit:
            raise ValueError("Release source is no longer main")

    require_main()
    release = api.call("GET", f"{releases}/tags/latest")
    if release.get("immutable") or release.get("draft") or release.get("tag_name") != "latest":
        raise ValueError("Expected the mutable rolling release already in use")
    release_id = release["id"]
    asset_api = f"{releases}/{release_id}/assets"

    def read_assets():
        assets = api.call("GET", asset_api + "?per_page=100")
        if len(assets) >= 100 or len({a["name"] for a in assets}) != len(assets):
            raise ValueError("Could not establish an unambiguous rolling asset inventory")
        return {a["name"]: a for a in assets}

    def verified(asset, name):
        return bool(asset and asset["state"] == "uploaded" and asset.get("digest") == hashes[name])

    def upload(path, name):
        # Names are constants or composed of the validated numeric version.
        return api.call("POST", f"https://uploads.github.com/{asset_api}?name={name}", upload=path)

    def rename(asset, name):
        api.call("PATCH", f"{releases}/assets/{asset['id']}", fields={"name": name})

    def remove(asset):
        api.call("DELETE", f"{releases}/assets/{asset['id']}")

    tag = api.call("GET", tag_ref)["object"]
    if tag.get("type") != "commit":
        raise ValueError("Expected a lightweight rolling release tag")
    versions = re.findall(rf"(?m)^Version: ({VERSION})\s*$", release.get("body") or "")
    if len(versions) != 1 or release_version(versions[0]) > requested:
        raise ValueError("Release version is unknown or newer than this bundle")
    assets = read_assets()
    staging_names = {name: f"mpei-stage-{version}-{name}" for name in FILES}
    prior_names = {name: f"mpei-prior-{version}-{name}" for name in FILES}
    staged_pattern = re.compile(rf"mpei-(?:stage|prior)-({VERSION})-({'|'.join(map(re.escape, FILES))})")
    for remote in assets:
        match = staged_pattern.fullmatch(remote)
        if match and release_version(match[1]) > requested:
            raise ValueError("A newer GPUI release is already staged")

    # The published release identity, if it exists, must match on an equal-version retry.
    if versions[0] == version and not all(verified(assets.get(n), n) for n in FILES):
        raise ValueError("This version is already recorded with different release assets")

    for name in FILES:
        if verified(assets.get(name), name):
            continue
        staged = assets.get(staging_names[name])
        if staged and staged["state"] == "starter":
            remove(staged)  # GitHub's placeholder for an interrupted upload.
            staged = None
        if not staged:
            staged = upload(files[name], staging_names[name])
        if not verified(staged, name):
            raise ValueError(f"Staged upload digest did not match {name}")
    assets = read_assets()
    if not all(verified(assets.get(n), n) or verified(assets.get(staging_names[n]), n) for n in FILES):
        raise ValueError("The complete verified bundle was not staged")

    for name in FILES:
        if verified(assets.get(name), name):
            continue
        require_main()
        canonical = assets.get(name)
        if canonical:
            if prior_names[name] in assets:
                raise ValueError(f"Ambiguous preserved asset for {name}")
            rename(canonical, prior_names[name])
        rename(assets[staging_names[name]], name)

    assets = read_assets()
    if not all(verified(assets.get(n), n) for n in FILES):
        raise ValueError("Canonical bundle verification failed")
    if retain_starter:
        name = f"MPEI-Lite-Win-Test-{version}.exe"
        retained = assets.get(name)
        if not retained:
            retained = upload(files[ASSET], name)
        if not verified(retained, ASSET):
            raise ValueError("Starter download digest did not match")

    notes = ("Standalone Windows x64 GPUI timetable. Open the executable and look up your group. "
             "Install updates from inside the app. The initial download is not Authenticode-signed.\n\n"
             f"[Third-party notices and corresponding source links](https://raw.githubusercontent.com/{REPO}/{commit}/"
             "docs/gpui-windows-third-party-notices.zip)\n\n"
             f"Version: {version}\nCommit: {commit}\nDigest: {hashes[ASSET]}")
    if tag.get("sha") != commit:
        require_main()
        api.call("PATCH", f"{repo}/git/refs/tags/latest", fields={"sha": commit, "force": True})
    if api.call("GET", tag_ref)["object"]["sha"] != commit:
        raise ValueError("Latest tag verification failed")
    if release.get("body") != notes:
        require_main()
        current = api.call("PATCH", f"{releases}/{release_id}",
                           fields={"name": "MPEI Lite Windows (GPUI)", "body": notes, "make_latest": "true"})
        if current.get("body") != notes or current.get("tag_name") != "latest":
            raise ValueError("Rolling release metadata verification failed")

    for name, asset in read_assets().items():
        match = staged_pattern.fullmatch(name)
        if match and release_version(match[1]) <= requested:
            require_main()
            remove(asset)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--public-key", required=True)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--openssl", default="openssl")
    parser.add_argument("--apply", action="store_true", help="Update the actual rolling GitHub release")
    parser.add_argument("--retain-starter", action="store_true", help="Keep a GPUI copy for testing the next update")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="mpei-publish-") as directory:
            files = verified_snapshot(args.bundle, Path(directory), args.version, args.commit,
                                      args.public_key, args.openssl)
            if args.apply:
                publish(GitHub(), args.version, args.commit, files, args.retain_starter)
            print(f"{args.version}: bundle verified" + (" and published" if args.apply else " (no writes)"))
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"GPUI release stopped: {error}\n")


if __name__ == "__main__":
    main()
