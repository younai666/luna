"""Fast read-only domain and symbol locator backed by docs/ARCHITECTURE.md."""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
ARCH_DOC = ROOT / 'docs' / 'ARCHITECTURE.md'
SKIP_FILES = {'rust/src/frb_generated.rs', 'lib/widgets/luna_icons.dart'}
SKIP_PREFIXES = ('lib/src/rust/',)
SCAN_ROOTS = ('rust/src', 'lib', 'android/app/src')
PATH_PREFIXES = ('lib/', 'rust/', 'android/', 'tool/', 'docs/', 'test/')
DECL_BY_SUFFIX = {
    '.rs': re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:const\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]+"\s+)?(?:fn|struct|enum|trait|type)\s+([A-Za-z_][A-Za-z0-9_]*)'),
    '.dart': re.compile(r'^\s*(?:abstract\s+|sealed\s+|base\s+|final\s+|interface\s+|mixin\s+)*(?:class|enum|mixin|extension(?:\s+type)?|typedef)\s+([A-Za-z_][A-Za-z0-9_]*)'),
    '.kt': re.compile(r'^\s*(?:(?:public|private|internal|protected|override|suspend|open|abstract|data|sealed|inline)\s+)*(?:fun|class|interface|object)\s+([A-Za-z_][A-Za-z0-9_]*)'),
}
PATH_TOKEN = re.compile(r'(?:lib|rust|android|tool|docs|test)/[A-Za-z0-9_./-]+')


def parse_domains() -> list[dict[str, str]]:
    if not ARCH_DOC.is_file():
        return []
    rows, headers = [], None
    for line in ARCH_DOC.read_text(encoding='utf-8').splitlines():
        s = line.strip()
        if not s.startswith('|'):
            headers = None
            continue
        cells = [c.strip() for c in s.strip('|').split('|')]
        if all(re.fullmatch(r':?-{2,}:?', c) for c in cells if c):
            continue
        low = [c.lower() for c in cells]
        if headers is None and any(k in low for k in ('domain', 'change')):
            headers = low
            continue
        if headers and len(cells) >= 2:
            rows.append({headers[i]: cells[i] for i in range(min(len(headers), len(cells)))})
    return rows


def row_paths(text: str) -> list[str]:
    out: list[str] = []
    for m in PATH_TOKEN.finditer(text):
        p = m.group(0).rstrip('.,;:`')
        if p.startswith(PATH_PREFIXES) and p not in out and (ROOT / p).exists():
            out.append(p)
    return out


def expand_files(paths: list[str]) -> list[Path]:
    seen, files = set(), []
    for base in ([ROOT / p for p in paths] if paths else [ROOT / p for p in SCAN_ROOTS]):
        for p in ([base] if base.is_file() else sorted(base.rglob('*')) if base.is_dir() else []):
            if not p.is_file() or p.suffix not in DECL_BY_SUFFIX or p in seen:
                continue
            rel = p.relative_to(ROOT).as_posix()
            if rel in SKIP_FILES or rel.startswith(SKIP_PREFIXES):
                continue
            seen.add(p)
            files.append(p)
    return files


def search_symbols(query: str, files: list[Path]) -> list[tuple[int, str, int, str]]:
    needle, hits = query.lower(), []
    for p in files:
        pat, rel = DECL_BY_SUFFIX[p.suffix], p.relative_to(ROOT).as_posix()
        try:
            lines = p.read_text(encoding='utf-8', errors='ignore').splitlines()
        except OSError:
            continue
        for lineno, line in enumerate(lines, 1):
            m = pat.match(line)
            if not m or needle not in m.group(1).lower():
                continue
            low = m.group(1).lower()
            hits.append((0 if low == needle else (1 if low.startswith(needle) else 2), rel, lineno, line.strip()[:100]))
    hits.sort(key=lambda h: (h[0], h[1], h[2]))
    return hits[:12]


def main() -> None:
    if hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8', errors='replace')
    rows, query = parse_domains(), ' '.join(sys.argv[1:]).strip()
    if not query:
        print('Luna domain routing map (docs/ARCHITECTURE.md):')
        for idx, r in enumerate(rows[:20], 1):
            domain = r.get('domain') or r.get('change') or ''
            files = ', '.join(row_paths(r.get('primary files') or r.get('files') or '')[:3])
            bridge = f" | bridge={r['bridge']}" if r.get('bridge') else ''
            print(f"{idx:2d}. {domain} -> {files or r.get('minimal check') or r.get('first regression') or ''}{bridge}")
        return print('Usage: python tool/locate.py <keyword>')
    tokens = [t for t in query.lower().split() if t]
    matched = [r for r in rows if all(t in ' '.join(r.values()).lower() for t in tokens)]
    domain_files: list[str] = []
    if matched:
        print(f'Matched domains ({len(matched)}):')
        for r in matched[:5]:
            files_col = r.get('primary files') or r.get('files') or ''
            domain_files.extend(p for p in row_paths(files_col) if p not in domain_files)
            print(f"- {r.get('domain') or r.get('change') or ''}")
            if files_col:
                print(f'  files: {files_col}')
            check = r.get('minimal check') or r.get('first regression') or ''
            if check:
                print(f"  test:  {check} | -Bridge: {r.get('bridge') or 'check'}")
    hits = search_symbols(query, expand_files(domain_files)) or (search_symbols(query, expand_files([])) if domain_files else [])
    print(f'Symbols (top {len(hits)}):')
    for _, rel, lineno, snippet in hits:
        print(f'  {rel}:{lineno}: {snippet}')
    if not matched and not hits:
        print('No matching domain or symbol. Run `python tool/locate.py` for the overview.')


if __name__ == '__main__':
    main()
