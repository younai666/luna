"""Regenerate both FRB outputs in isolation and compare without editing the checkout."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DART = Path('lib/src/rust')
RUST = Path('rust/src/frb_generated.rs')


def bindings(root):
    files = [root / RUST, *(root / DART).rglob('*.dart')]
    return {p.relative_to(root): p.read_bytes().replace(b'\r\n', b'\n') for p in files}


def main():
    expected = bindings(ROOT)
    with tempfile.TemporaryDirectory(prefix='luna-frb-') as folder:
        work = Path(folder)
        paths = subprocess.check_output(
            ['git', 'ls-files', '-co', '--exclude-standard', '-z', '--', 'rust', 'rust_builder',
             'pubspec.yaml', 'pubspec.lock', 'rust-toolchain.toml', 'flutter_rust_bridge.yaml',
             '.cargo/config.toml', 'analysis_options.yaml'], cwd=ROOT,
        ).decode().split('\0')
        for name in filter(None, paths):
            if (ROOT / name).is_file():
                (work / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, work / name)
        (work / 'lib').mkdir()
        env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / 'rust/target'), CARGO_NET_OFFLINE='true')
        for command in (['flutter', 'pub', 'get', '--offline', '--enforce-lockfile'],
                        ['flutter_rust_bridge_codegen', 'generate']):
            subprocess.run([shutil.which(command[0]) or command[0], *command[1:]],
                           cwd=work, env=env, check=True)
        actual = bindings(work)
    changed = sorted(str(p) for p in expected.keys() | actual.keys() if expected.get(p) != actual.get(p))
    if changed:
        raise SystemExit('Bridge drift: ' + ', '.join(changed))
    print(f'Bridge matches ({len(actual)} files).')


if __name__ == '__main__':
    main()
