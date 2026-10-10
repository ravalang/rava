#!/usr/bin/env python3
"""Prepare the bundled Rava grammar and Zed extension for local installation."""
from pathlib import Path
import shutil
import subprocess


def prepare(root):
    root = root.resolve()
    extension = root / 'zed-rava'
    mirror = root / 'grammar-local'
    manifest = extension / 'extension.toml'
    if mirror.exists() or manifest.exists():
        raise ValueError('editor assets already prepared; use a fresh extracted bundle')
    shutil.copytree(root / 'tree-sitter-rava', mirror)
    def git(*args):
        return subprocess.check_output(['git', '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=/dev/null',
                                       '-C', str(mirror), *args], stderr=subprocess.STDOUT, text=True, timeout=30).strip()
    git('init', '-q')
    git('add', '.')
    git('-c', 'user.name=Rava release', '-c', 'user.email=rava-release@localhost',
        'commit', '-q', '-m', 'Rava grammar release snapshot')
    revision = git('rev-parse', 'HEAD')
    text = (extension / 'extension.template.toml').read_text()
    text = text.replace('@@EXTENSION_REPOSITORY@@', root.as_uri()).replace('@@GRAMMAR_REPOSITORY@@', mirror.as_uri()).replace('@@GRAMMAR_REV@@', revision)
    if '@@' in text: raise ValueError('unresolved extension template')
    manifest.write_text(text)
    return extension


if __name__ == '__main__':
    extension = prepare(Path(__file__).resolve().parent)
    print('Prepared Zed extension:', extension)
    print('Put the bundle bin directory on PATH, then use Zed: Install Dev Extension.')
