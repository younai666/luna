"""Check Git-visible source paths, likely secrets, doc links, and FRB boundaries."""

from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PRIVATE = re.compile(
    r'(?i)(?:^|/)(?:\.env(?:\..*)?|(?:key|local)\.properties|'
    r'.*\.(?:jks|keystore|p12|pem|key|luna|(?:db|sqlite3?)(?:-wal|-shm)?|apk|aab))$'
)
SECRET = re.compile(rb'\bsk-[a-zA-Z0-9_-]{32,}|-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----')
RAW_ICON = re.compile(r'\b(?:Icon\s*\(|(?:Icons|CupertinoIcons)\s*\.)')

CHECKED_DOCS = (
    'AGENTS.md',
    'rust/AGENTS.md',
    'lib/AGENTS.md',
    'android/AGENTS.md',
    'docs/HANDOFF.md',
    'docs/ARCHITECTURE.md',
)
DOC_PREFIXES = ('lib/', 'rust/', 'android/', 'tool/', 'docs/', 'test/')
MD_LINK = re.compile(r'\[[^\]]+\]\(([^)]+)\)')
BACKTICK = re.compile(r'`([^`]+)`')
LINE_SUFFIX = re.compile(r'(?:#L\d+(?:-L?\d+)?|:\d+(?:-\d+)?)$')

UI_PREFIXES = ('lib/screens/', 'lib/widgets/', 'lib/chat/')
DART_IMPORT = re.compile(r"""import\s+['"]([^'"]+)['"]([^;]*);""")
STATEFUL_FRB_EXEMPTIONS = {
    'api/character_memory.dart': frozenset({
        'previewMemories', 'importMemories', 'exportMemories', 'memoryBatches', 'undoMemoryBatch',
    }),
    'api/provider_config.dart': frozenset({
        'exportCharacterCards', 'previewCharacterCardImport',
    }),
    'api/chat_completion.dart': frozenset(),
    'api/group_chat.dart': frozenset(),
    'api/private_chat.dart': frozenset(),
    'api/stickers.dart': frozenset(),
}
COHESION_EXEMPT_NAMES = frozenset({'tests.rs', 'luna_icons.dart'})


def is_cohesion_exempt(path: Path) -> bool:
    return path.name in COHESION_EXEMPT_NAMES or path.name.endswith('_tests.rs')


def strip_dart_comments(text: str) -> str:
    """Replace Dart // and /* */ comments with spaces (preserving newlines and string literals)."""
    out: list[str] = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ''
        # Raw strings r'...' / r"..." / r'''...''' / r"""..."""
        if ch == 'r' and nxt in ("'", '"') and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == '_')):
            triple = text[i + 1:i + 4] in ("'''", '"""')
            quote = text[i + 1:i + 4] if triple else nxt
            out.append(text[i:i + 1 + len(quote)])
            i += 1 + len(quote)
            while i < n:
                if text.startswith(quote, i):
                    out.append(quote)
                    i += len(quote)
                    break
                out.append(text[i])
                i += 1
            continue
        # Normal / triple-quoted strings
        if ch in ("'", '"'):
            triple = text[i:i + 3] in ("'''", '"""')
            quote = text[i:i + 3] if triple else ch
            out.append(quote)
            i += len(quote)
            while i < n:
                if text[i] == '\\' and i + 1 < n:
                    out.append(text[i:i + 2])
                    i += 2
                    continue
                if text.startswith(quote, i):
                    out.append(quote)
                    i += len(quote)
                    break
                out.append(text[i])
                i += 1
            continue
        # Line comment
        if ch == '/' and nxt == '/':
            while i < n and text[i] != '\n':
                out.append(' ')
                i += 1
            continue
        # Block comment (supports nesting)
        if ch == '/' and nxt == '*':
            depth = 1
            out.append('  ')
            i += 2
            while i < n and depth > 0:
                if text[i] == '/' and i + 1 < n and text[i + 1] == '*':
                    depth += 1
                    out.append('  ')
                    i += 2
                elif text[i] == '*' and i + 1 < n and text[i + 1] == '/':
                    depth -= 1
                    out.append('  ')
                    i += 2
                else:
                    out.append('\n' if text[i] == '\n' else ' ')
                    i += 1
            continue
        out.append(ch)
        i += 1
    return ''.join(out)


def extract_frb_functions(api_rel: str) -> set[str]:
    api_path = ROOT / 'lib' / 'src' / 'rust' / api_rel
    if not api_path.is_file():
        return set()
    lines = api_path.read_text(encoding='utf-8').splitlines()
    fns: set[str] = set()
    for i, line in enumerate(lines):
        if not line or line[0].isspace():
            continue
        if line.startswith(('//', 'class ', 'abstract ', 'enum ', 'import ', 'export ', 'part ', '@', 'typedef ', 'sealed ', '}')):
            continue
        j = i
        while j < len(lines) and not lines[j].rstrip().endswith(';'):
            j += 1
        stmt = '\n'.join(lines[i:j + 1])
        if 'RustLib.instance.api.' in stmt and '=>' in stmt:
            m = re.match(r'^.+?\b([a-z][a-zA-Z0-9_]*)\s*\(', stmt, re.S)
            if m:
                fns.add(m.group(1))
    return fns - STATEFUL_FRB_EXEMPTIONS[api_rel]


def check_doc_links() -> list[str]:
    errors: list[str] = []
    for doc_rel in CHECKED_DOCS:
        doc = ROOT / doc_rel
        if not doc.is_file():
            continue
        text = doc.read_text(encoding='utf-8')
        for m in MD_LINK.finditer(text):
            raw = m.group(1).strip()
            if raw.startswith(('http://', 'https://', 'mailto:', '#', 'file://')):
                continue
            target = raw.split('#', 1)[0]
            if not target or any(ch in target for ch in ('<', '*', '{', '}')):
                continue
            if not (doc.parent / target).resolve().exists():
                line = text.count('\n', 0, m.start()) + 1
                errors.append(f'{doc_rel}:{line}: dead markdown link `{raw}`')
        for m in BACKTICK.finditer(text):
            raw = m.group(1).strip()
            if not raw.startswith(DOC_PREFIXES):
                continue
            if any(ch in raw for ch in ('<', '*', '{', '}', ' ')) or '...' in raw:
                continue
            cleaned = LINE_SUFFIX.sub('', raw)
            if not (ROOT / cleaned).exists():
                line = text.count('\n', 0, m.start()) + 1
                errors.append(f'{doc_rel}:{line}: dead repo path `{raw}`')
    return errors


def check_stateful_frb_calls(rel_name: str, text: str, restricted: dict[str, set[str]]) -> list[str]:
    if not rel_name.startswith(UI_PREFIXES) or not rel_name.endswith('.dart'):
        return []
    hits: list[str] = []
    for m in DART_IMPORT.finditer(text):
        uri, tail = m.group(1), m.group(2)
        for api_rel, fns in restricted.items():
            if not fns or not uri.endswith('src/rust/' + api_rel):
                continue
            alias_m = re.search(r'\bas\s+([A-Za-z_][A-Za-z0-9_]*)', tail)
            alias = alias_m.group(1) if alias_m else None
            show_m = re.search(r'\bshow\s+(.+)', tail, re.S)
            hide_m = re.search(r'\bhide\s+(.+)', tail, re.S)
            targets = fns
            if show_m:
                shown = {x.strip() for x in show_m.group(1).split(',') if x.strip()}
                targets = fns & shown
            elif hide_m:
                hidden = {x.strip() for x in hide_m.group(1).split(',') if x.strip()}
                targets = fns - hidden
            for fn in sorted(targets):
                pat = (rf'\b{re.escape(alias)}\.{re.escape(fn)}\s*\(' if alias
                       else rf'(?<![A-Za-z0-9_$.]){re.escape(fn)}\s*\(')
                for hm in re.finditer(pat, text):
                    line = text.count('\n', 0, hm.start()) + 1
                    hits.append(f'{rel_name}:{line}: disallowed direct FRB call `{fn}()` from {api_rel}; route through LunaRustBridge/LunaGroupBridge')
    return hits


def main() -> None:
    if hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8', errors='replace')
    report_hotspots = '--report-hotspots' in sys.argv[1:]
    names = subprocess.check_output(
        ['git', 'ls-files', '-co', '--exclude-standard', '-z'], cwd=ROOT,
    ).decode().split('\0')
    restricted = {api_rel: extract_frb_functions(api_rel) for api_rel in STATEFUL_FRB_EXEMPTIONS}
    problems: list[str] = []
    hotspots: list[tuple[int, str]] = []
    for name in filter(None, names):
        if '__pycache__' in Path(name).parts or name.endswith('.pyc'):
            continue
        path = ROOT / name
        if not path.is_file():
            continue
        if path.is_symlink() or (PRIVATE.search(name) and path.name != '.env.example'):
            problems.append(name)
            continue
        data = path.read_bytes()
        if SECRET.search(data):
            problems.append(name)
        if name.startswith('lib/src/rust/') or name == 'rust/src/frb_generated.rs':
            continue
        if name.startswith('lib/') and name.endswith('.dart'):
            stripped = strip_dart_comments(data.decode('utf-8', errors='ignore'))
            if name != 'lib/widgets/luna_icons.dart' and RAW_ICON.search(stripped):
                problems.append(f'{name}: use Luna icons')
            problems.extend(check_stateful_frb_calls(name, stripped, restricted))
        if name.startswith(('lib/', 'rust/src/', 'android/app/src/')) and path.suffix in ('.dart', '.rs', '.kt'):
            if not is_cohesion_exempt(path):
                lines = data.count(b'\n')
                if lines > 1200:
                    print(f'Review cohesion: {name} ({lines} lines)')
                if report_hotspots and lines > 800:
                    hotspots.append((lines, name))
    problems.extend(check_doc_links())
    if report_hotspots:
        print('Hotspots (>800 lines, top 20):')
        for lines, name in sorted(hotspots, reverse=True)[:20]:
            print(f'  {lines:5d} {name}')
    if problems:
        raise SystemExit('Review before committing:\n' + '\n'.join(problems))
    print('Source safety check passed (tracked and non-ignored files).')


if __name__ == '__main__':
    main()
