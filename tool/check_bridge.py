"""Regenerate both FRB outputs in isolation and compare without editing the checkout."""

import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DART = Path('lib/src/rust')
RUST = Path('rust/src/frb_generated.rs')
STAMP = ROOT / 'rust/target/.frb-check-stamp'
COPY_PATHS = (
    'rust', 'rust_builder', 'pubspec.yaml', 'pubspec.lock',
    'rust-toolchain.toml', 'flutter_rust_bridge.yaml',
    '.cargo/config.toml', 'analysis_options.yaml',
)
HASH_PATHS = (
    'rust/src', 'lib/src/rust', 'rust/Cargo.toml', 'rust/Cargo.lock',
    'rust/build.rs', 'rust/cargokit.yaml', 'rust/rustfmt.toml',
    'rust-toolchain.toml', 'flutter_rust_bridge.yaml',
    'pubspec.yaml', 'pubspec.lock', '.cargo/config.toml',
    'analysis_options.yaml',
)


def bindings(root):
    files = [root / RUST, *(root / DART).rglob('*.dart')]
    return {p.relative_to(root): p.read_bytes().replace(b'\r\n', b'\n') for p in files}


def frb_version():
    exe = shutil.which('flutter_rust_bridge_codegen') or 'flutter_rust_bridge_codegen'
    return subprocess.check_output([exe, '--version'], text=True).strip()


def input_digest(version):
    digest = hashlib.sha256()
    digest.update(f'frb:{version}\0'.encode())
    digest.update(Path(__file__).read_bytes().replace(b'\r\n', b'\n'))
    digest.update(b'\0')
    paths = subprocess.check_output(
        ['git', 'ls-files', '-co', '--exclude-standard', '-z', '--', *HASH_PATHS],
        cwd=ROOT,
    ).decode().split('\0')
    for name in sorted(set(filter(None, paths))):
        path = ROOT / name
        if not path.is_file():
            continue
        digest.update(name.encode('utf-8'))
        digest.update(b'\0')
        digest.update(path.read_bytes().replace(b'\r\n', b'\n'))
        digest.update(b'\0')
    return digest.hexdigest()


def read_stamp():
    try:
        return STAMP.read_text(encoding='utf-8').strip()
    except OSError:
        return ''


def write_stamp(value):
    try:
        STAMP.parent.mkdir(parents=True, exist_ok=True)
        STAMP.write_text(value + '\n', encoding='utf-8')
    except OSError:
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--force', action='store_true', help='Bypass verification stamp cache.')
    parser.add_argument(
        '--check-stamp',
        action='store_true',
        help='Exit 0 if stamp matches, 2 if regeneration is required.',
    )
    args = parser.parse_args()

    expected = bindings(ROOT)
    version = frb_version()
    digest = input_digest(version)
    if not args.force and read_stamp() == digest:
        print(f'Bridge matches ({len(expected)} files, cached).')
        return
    if args.check_stamp:
        raise SystemExit(2)

    with tempfile.TemporaryDirectory(prefix='luna-frb-') as folder:
        work = Path(folder)
        paths = subprocess.check_output(
            ['git', 'ls-files', '-co', '--exclude-standard', '-z', '--', *COPY_PATHS],
            cwd=ROOT,
        ).decode().split('\0')
        for name in filter(None, paths):
            if (ROOT / name).is_file():
                (work / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, work / name)
        (work / 'lib').mkdir()
        env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / 'rust/target'), CARGO_NET_OFFLINE='true')
        for command in (['flutter', 'pub', 'get', '--offline', '--enforce-lockfile'],
                        ['flutter_rust_bridge_codegen', 'generate', '--no-deps-check']):
            subprocess.run([shutil.which(command[0]) or command[0], *command[1:]],
                           cwd=work, env=env, check=True)
        actual = bindings(work)
    changed = sorted(str(p) for p in expected.keys() | actual.keys() if expected.get(p) != actual.get(p))
    if changed:
        raise SystemExit('Bridge drift: ' + ', '.join(changed))
    write_stamp(digest)
    print(f'Bridge matches ({len(actual)} files).')


if __name__ == '__main__':
    main()
