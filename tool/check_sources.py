"""Check Git-visible source paths and likely secrets; never print matched contents."""

from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
PRIVATE = re.compile(
    r'(?i)(?:^|/)(?:\.env(?:\..*)?|(?:key|local)\.properties|'
    r'.*\.(?:jks|keystore|p12|pem|key|luna|(?:db|sqlite3?)(?:-wal|-shm)?|apk|aab))$'
)
SECRET = re.compile(rb'\bsk-[a-zA-Z0-9_-]{32,}|-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----')


def main():
    names = subprocess.check_output(
        ['git', 'ls-files', '-co', '--exclude-standard', '-z'], cwd=ROOT,
    ).decode().split('\0')
    problems = []
    for name in filter(None, names):
        path = ROOT / name
        if not path.is_file():
            continue
        if path.is_symlink() or (PRIVATE.search(name) and path.name != '.env.example') or SECRET.search(path.read_bytes()):
            problems.append(name)
    if problems:
        raise SystemExit('Review before committing:\n' + '\n'.join(problems))
    print('Source safety check passed (tracked and non-ignored files).')


if __name__ == '__main__':
    main()
