"""Validate a tagged Luna build and stage signed direct-download APKs."""

import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

from check_sources import PRIVATE


ROOT = Path(__file__).resolve().parents[1]
ABIS = ("arm64-v8a", "armeabi-v7a", "x86_64")
ANDROID_BUILD_TOOLS = "36.0.0"
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(alpha|beta|rc)\.(0|[1-9][0-9]*))?")
STAGES = {"alpha": 0, "beta": 1, "rc": 2, None: 3}


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, encoding="utf-8", stderr=subprocess.STDOUT)


def tag_order(tag):
    match = VERSION.fullmatch(tag[1:]) if tag.startswith("v") else None
    if not match:
        return None
    major, minor, patch, stage, sequence = match.groups()
    return int(major), int(minor), int(patch), STAGES[stage], int(sequence or 0)


def pubspec_version(text):
    match = re.search(r"(?m)^version: *([^\s+]+)\+([1-9][0-9]*) *(?:#.*)?$", text)
    if not match:
        raise ValueError("pubspec.yaml must declare versionName+versionCode")
    return match[1], int(match[2])


def verify_version(tag, minimum_code):
    order = tag_order(tag)
    if order is None:
        raise ValueError("Use a Luna tag such as v1.0.0-beta.3")
    ref = f"refs/tags/{tag}"
    if command("git", "rev-parse", f"{ref}^{{commit}}") != command("git", "rev-parse", "HEAD"):
        raise ValueError("Check out the exact release tag")
    version, code = pubspec_version(command("git", "show", f"{ref}:pubspec.yaml"))
    if version != tag[1:] or pubspec_version((ROOT / "pubspec.yaml").read_text(encoding="utf-8")) != (version, code):
        raise ValueError("The release tag and pubspec.yaml must declare the same version")
    if not minimum_code <= code <= 2_147_483_647:
        raise ValueError(f"versionCode must be at least {minimum_code} and fit a signed Android integer")
    for earlier in command("git", "tag", "--list", "v*").splitlines():
        prior_order = tag_order(earlier)
        if earlier == tag or prior_order is None:
            continue
        if prior_order >= order:
            raise ValueError(f"Release tag must sort after {earlier}")
        _, prior_code = pubspec_version(command("git", "show", f"refs/tags/{earlier}:pubspec.yaml"))
        if code <= prior_code:
            raise ValueError(f"versionCode must exceed {prior_code} from {earlier}")
    return version, code


def release_policy():
    path = ROOT / "android" / "github-release.properties"
    return dict(line.split("=", 1) for line in path.read_text(encoding="ascii").splitlines() if line)


def verify_apk(apk, abi, version, code, policy, build_tools):
    aapt = build_tools / ("aapt.exe" if os.name == "nt" else "aapt")
    apksigner = build_tools / ("apksigner.bat" if os.name == "nt" else "apksigner")
    if not 0 < apk.stat().st_size <= 128 * 1024 * 1024:
        raise ValueError(f"{apk.name}: size is outside the in-app download limit")
    badging = command(str(aapt), "dump", "badging", str(apk))
    if 'application-debuggable' in badging:
        raise ValueError(f"{apk.name}: debuggable APK")
    package_line = next((line for line in badging.splitlines() if line.startswith("package: ")), "")
    fields = dict(re.findall(r"([A-Za-z]+)='([^']*)'", package_line))
    if (fields.get("name"), fields.get("versionName"), fields.get("versionCode"), fields.get("split", "")) != (
        policy["applicationId"], version, str(code), ""
    ):
        raise ValueError(f"{apk.name}: unexpected package ID, version or split manifest")
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        if any(PRIVATE.search(name) for name in names):
            raise ValueError(f"{apk.name}: sensitive file in archive")
        if any(name.startswith("lib/") and not name.startswith(f"lib/{abi}/") and not name.endswith("/") for name in names):
            raise ValueError(f"{apk.name}: contains native files for a different ABI")
        for so in ("libapp.so", "libflutter.so", "librust_lib_luna.so"):
            if archive.getinfo(f"lib/{abi}/{so}").file_size == 0:
                raise ValueError(f"{apk.name}: {so} is empty")
    signers = re.findall(
        r"(?m)^Signer #[0-9]+ certificate SHA-256 digest: ([a-fA-F0-9]+)$",
        command(str(apksigner), "verify", "--print-certs", str(apk)),
    )
    if [signer.lower() for signer in signers] != [policy["certificateSha256"]]:
        raise ValueError(f"{apk.name}: APK signature does not match the public Luna Beta certificate")


def build_tools_path(sdk):
    if not sdk:
        raise ValueError("Pass --sdk or set ANDROID_HOME")
    return Path(sdk).resolve() / "build-tools" / ANDROID_BUILD_TOOLS


def checksum(asset):
    with asset.open("rb") as apk:
        return f"{hashlib.file_digest(apk, 'sha256').hexdigest()}  {asset.name}"


def verify_archive(folder, sdk, version, code, policy):
    tools = build_tools_path(sdk)
    assets = [folder / f"Luna-{version}-{abi}.apk" for abi in ABIS]
    if set(folder.glob("*.apk")) != set(assets):
        raise ValueError("Expected exactly the three release APKs for the current version")
    sums = (folder / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines()
    if sorted(sums) != sorted(map(checksum, assets)):
        raise ValueError("SHA256SUMS.txt does not match release assets")
    align = tools / ("zipalign.exe" if os.name == "nt" else "zipalign")
    for abi, asset in zip(ABIS, assets):
        verify_apk(asset, abi, version, code, policy, tools)
        command(str(align), "-c", "-P", "16", "4", str(asset))


def prepare_assets(apk_dir, output, sdk, version, code, policy):
    tools = build_tools_path(sdk)
    align = tools / ("zipalign.exe" if os.name == "nt" else "zipalign")
    for abi in ABIS:
        verify_apk(apk_dir / f"app-{abi}-release.apk", abi, version, code, policy, tools)
    output.mkdir(parents=True, exist_ok=True)
    sums = []
    for abi in ABIS:
        asset = output / f"Luna-{version}-{abi}.apk"
        shutil.copyfile(apk_dir / f"app-{abi}-release.apk", asset)
        command(str(align), "-c", "-P", "16", "4", str(asset))
        sums.append(checksum(asset))
    (output / "SHA256SUMS.txt").write_text("\n".join(sums) + "\n", encoding="ascii", newline="\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag", nargs="?")
    parser.add_argument("--verify-archive", type=Path, help="Check existing assets only; never stage a release")
    parser.add_argument("--check-version", action="store_true")
    parser.add_argument("--sdk", default=os.environ.get("ANDROID_HOME"))
    parser.add_argument("--apk-dir", type=Path, default=ROOT / "build/app/outputs/flutter-apk")
    parser.add_argument("--output", type=Path, default=ROOT / "build/github-release")
    args = parser.parse_args()
    if bool(args.tag) == bool(args.verify_archive) or (args.verify_archive and args.check_version):
        parser.error("provide a tag [--check-version] or --verify-archive DIR")
    try:
        policy = release_policy()
        if args.verify_archive:
            version, code = pubspec_version((ROOT / "pubspec.yaml").read_text(encoding="utf-8"))
            verify_archive(args.verify_archive.resolve(), args.sdk, version, code, policy)
        else:
            version, code = verify_version(args.tag, int(policy["minimumVersionCode"]))
            if not args.check_version:
                prepare_assets(args.apk_dir.resolve(), args.output.resolve(), args.sdk, version, code, policy)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile) as error:
        parser.exit(1, f"Luna release verification failed: {error}\n")
    print(f"Verified Luna {version} ({code})")


if __name__ == "__main__":
    main()
