"""Fast read-only domain and symbol locator backed by docs/ARCHITECTURE.md."""

import argparse
import json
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
    '.rs': re.compile(
        r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:const\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]+"\s+)?'
        r'(?:fn|struct|enum|trait|type|mod|impl(?:<[^>]*>)?)\s+([A-Za-z_][A-Za-z0-9_]*)'
    ),
    '.dart': re.compile(
        r'^\s*(?:abstract\s+|sealed\s+|base\s+|final\s+|interface\s+|mixin\s+)*'
        r'(?:class|enum|mixin|extension(?:\s+type)?|typedef)\s+([A-Za-z_][A-Za-z0-9_]*)'
    ),
    '.kt': re.compile(
        r'^\s*(?:(?:public|private|internal|protected|override|suspend|open|abstract|data|sealed|inline)\s+)*'
        r'(?:fun|class|interface|object)\s+([A-Za-z_][A-Za-z0-9_]*)'
    ),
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


def search_symbols(query: str, files: list[Path], limit: int = 12) -> list[dict[str, object]]:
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
            rank = 0 if low == needle else (1 if low.startswith(needle) else 2)
            hits.append((rank, rel, lineno, line.strip()[:100], m.group(1)))
    hits.sort(key=lambda h: (h[0], h[1], h[2]))
    return [{'file': h[1], 'line': h[2], 'symbol': h[4], 'snippet': h[3]} for h in hits[:limit]]


def search_refs(symbol: str, files: list[Path], limit: int = 25) -> list[dict[str, object]]:
    pat = re.compile(rf'\b{re.escape(symbol)}\b')
    refs: list[dict[str, object]] = []
    for p in files:
        rel = p.relative_to(ROOT).as_posix()
        try:
            lines = p.read_text(encoding='utf-8', errors='ignore').splitlines()
        except OSError:
            continue
        for lineno, line in enumerate(lines, 1):
            if pat.search(line):
                refs.append({'file': rel, 'line': lineno, 'snippet': line.strip()[:120]})
                if len(refs) >= limit:
                    return refs
    return refs


def main() -> None:
    if hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8', errors='replace')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('query', nargs='*', help='Keyword(s) to match domain or symbols')
    parser.add_argument('--json', action='store_true', help='Emit machine-readable JSON')
    parser.add_argument('--domain', type=int, help='Show a specific domain by 1-based index')
    parser.add_argument('--refs', metavar='SYMBOL', help='Find references to an exact identifier')
    parser.add_argument('--limit', type=int, default=12, help='Max symbol/ref hits')
    args = parser.parse_args()

    rows = parse_domains()

    if args.refs:
        refs = search_refs(args.refs, expand_files([]), limit=max(args.limit, 25))
        if args.json:
            print(json.dumps({'refs_for': args.refs, 'refs': refs}, ensure_ascii=False, indent=2))
            return
        print(f'References for `{args.refs}` (top {len(refs)}):')
        for r in refs:
            print(f"  {r['file']}:{r['line']}: {r['snippet']}")
        return

    if args.domain is not None:
        if not 1 <= args.domain <= len(rows):
            raise SystemExit(f'Domain index out of range (1..{len(rows)}).')
        r = rows[args.domain - 1]
        if args.json:
            print(json.dumps({'index': args.domain, **r, 'resolved_files': row_paths(r.get('primary files') or r.get('files') or '')}, ensure_ascii=False, indent=2))
            return
        print(f"{args.domain}. {r.get('domain') or r.get('change') or ''}")
        print(f"  files: {r.get('primary files') or r.get('files') or ''}")
        print(f"  syms:  {r.get('key symbols') or ''}")
        print(f"  test:  {r.get('minimal check') or r.get('first regression') or ''} | bridge={r.get('bridge') or 'check'}")
        return

    query = ' '.join(args.query).strip()
    if not query:
        if args.json:
            out = [
                {
                    'index': idx,
                    'domain': r.get('domain') or r.get('change') or '',
                    'files': row_paths(r.get('primary files') or r.get('files') or ''),
                    'test': r.get('minimal check') or r.get('first regression') or '',
                    'bridge': r.get('bridge') or '',
                }
                for idx, r in enumerate(rows[:20], 1)
            ]
            print(json.dumps({'domains': out}, ensure_ascii=False, indent=2))
            return
        print('Luna domain routing map (docs/ARCHITECTURE.md):')
        for idx, r in enumerate(rows[:20], 1):
            domain = r.get('domain') or r.get('change') or ''
            files = ', '.join(row_paths(r.get('primary files') or r.get('files') or '')[:3])
            bridge = f" | bridge={r['bridge']}" if r.get('bridge') else ''
            print(f"{idx:2d}. {domain} -> {files or r.get('minimal check') or r.get('first regression') or ''}{bridge}")
        print('Usage: python tool/locate.py <keyword> [--json] [--domain N] [--refs SYMBOL]')
        return

    tokens = [t for t in query.lower().split() if t]
    matched = [r for r in rows if all(t in ' '.join(r.values()).lower() for t in tokens)]
    domain_files: list[str] = []
    for r in matched[:5]:
        files_col = r.get('primary files') or r.get('files') or ''
        domain_files.extend(p for p in row_paths(files_col) if p not in domain_files)
    symbols = search_symbols(query, expand_files(domain_files), limit=args.limit) or (
        search_symbols(query, expand_files([]), limit=args.limit) if domain_files else []
    )

    if args.json:
        print(json.dumps({
            'query': query,
            'domains': [
                {
                    'domain': r.get('domain') or r.get('change') or '',
                    'files': row_paths(r.get('primary files') or r.get('files') or ''),
                    'test': r.get('minimal check') or r.get('first regression') or '',
                    'bridge': r.get('bridge') or '',
                }
                for r in matched[:5]
            ],
            'symbols': symbols,
        }, ensure_ascii=False, indent=2))
        return

    if matched:
        print(f'Matched domains ({len(matched)}):')
        for r in matched[:5]:
            files_col = r.get('primary files') or r.get('files') or ''
            print(f"- {r.get('domain') or r.get('change') or ''}")
            if files_col:
                print(f'  files: {files_col}')
            check = r.get('minimal check') or r.get('first regression') or ''
            if check:
                print(f"  test:  {check} | -Bridge: {r.get('bridge') or 'check'}")
    print(f'Symbols (top {len(symbols)}):')
    for h in symbols:
        print(f"  {h['file']}:{h['line']}: {h['snippet']}")
    if not matched and not symbols:
        print('No matching domain or symbol. Run `python tool/locate.py` for the overview.')


if __name__ == '__main__':
    main()
