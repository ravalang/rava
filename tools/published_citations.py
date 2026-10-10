#!/usr/bin/env python3
"""Check that a published tree's design citations and links resolve (Design 128).

Every design a file cites must have its design note in docs/design/, and every relative
markdown link must name a file inside the tree. The gate runs this in a published tree; the
same rules judge an export before it is published.

  published_citations.py --root DIR   check every tracked file under DIR
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

MARKDOWN_LINK = re.compile(r'\]\(([^)\s#]+)(?:#[^)\s]*)?\)')
DESIGN_CITATION = re.compile(r'\b[Dd]esigns? ((?:\d+)(?:(?:, | and | or |–|-)\d+)*)|docs/design/(\d+)')
MAX_FILE_BYTES = 256 * 1024 * 1024
# The gate keys this check on every tracked file, notes and markdown included (Design 128).
KEY_SCOPE = ('docs/', '*.md')


def public_designs(folder, designs=None):
    """Numbers of the design notes under folder/docs/design (or under `designs`)."""
    designs = Path(folder) / 'docs/design' if designs is None else Path(designs)
    return {int(match.group(1)) for path in designs.glob('*.md')
            if (match := re.match(r'(\d+)-', path.name))} if designs.is_dir() else set()


def cited(text):
    """(design number, offset) for every design a text cites."""
    for match in DESIGN_CITATION.finditer(text):
        for number in re.findall(r'\d+', match.group(1) or match.group(2)):
            yield int(number), match.start()


def citation_hits(name, text, designs):
    """A hit for each cited design that is not among `designs`."""
    return [{'path': name, 'role': 'design-citation', 'line': text.count('\n', 0, start) + 1,
             'text': f'Design {number} has no public version'}
            for number, start in cited(text) if number not in designs]


def broken_links(folder, name, text):
    """Relative markdown links that leave the tree or name nothing in it."""
    hits = []
    for match in MARKDOWN_LINK.finditer(text):
        target = match.group(1)
        if re.match(r'^[a-z][a-z0-9+.-]*:', target) or target.startswith('/'):
            continue
        resolved = (Path(folder) / name).parent / target
        inside = os.path.normpath(resolved).startswith(os.path.normpath(folder) + os.sep)
        if not inside or not resolved.exists():
            hits.append({'path': name, 'role': 'link', 'line': text.count('\n', 0, match.start()) + 1,
                         'text': target[:80]})
    return hits


def tracked(root):
    result = subprocess.run(['git', 'ls-files', '-z'], cwd=root, capture_output=True, check=True)
    return sorted(name for name in result.stdout.decode().split('\0') if name)


def check(root, files=None, designs=None):
    """Hits for every tracked text file of a published tree; absence of files is a hit."""
    root = Path(root)
    files = tracked(root) if files is None else files
    designs = public_designs(root) if designs is None else designs
    if not files:
        return [{'path': str(root), 'role': 'missing', 'line': 0, 'text': 'no files to check'}]
    hits = []
    for name in files:
        path = root / name
        if not path.is_file() or path.is_symlink():
            continue
        data = path.read_bytes()[:MAX_FILE_BYTES]
        if b'\0' in data:
            continue
        text = data.decode('utf-8', errors='replace')
        hits.extend(citation_hits(name, text, designs))
        if name.endswith('.md'):
            hits.extend(broken_links(root, name, text))
    return hits


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--root', type=Path, required=True)
    args = parser.parse_args(argv)
    hits = check(args.root.resolve())
    print(json.dumps({'passed': not hits, 'hits': hits[:200], 'count': len(hits)}, indent=2))
    return 0 if not hits else 1


if __name__ == '__main__':
    sys.exit(main())
