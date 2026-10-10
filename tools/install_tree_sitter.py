"""Fetch the pinned verification CLI explicitly, with bounded bytes and SHA-256."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent.parent
PIN = json.loads((ROOT / 'tools/verification_tools.json').read_text())['tree_sitter']


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--destination', type=Path, default=ROOT / 'target/verification-tools/tree-sitter')
    p.add_argument('--platform', choices=['macos-arm64', 'macos-x64', 'linux-arm64', 'linux-x64'])
    a = p.parse_args()
    system = a.platform or (('macos' if platform.system() == 'Darwin' else 'linux') + '-' + ('arm64' if platform.machine() in ['arm64','aarch64'] else 'x64'))
    asset = PIN['assets']['tree-sitter-' + system + '.gz']
    destination = a.destination.resolve()
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists():
        if system == a.platform and a.platform is not None:
            raise SystemExit('destination exists; preserve it and choose a fresh destination')
        version = subprocess.check_output([destination, '--version'], text=True).split()[1]
        if version != PIN['version']: raise SystemExit('existing Tree-sitter version differs; choose a fresh destination')
        print('Pinned Tree-sitter already installed:', destination)
        return
    with tempfile.TemporaryDirectory(prefix='rava-tree-sitter-') as directory:
        archive = Path(directory) / 'download.gz'
        subprocess.run(['curl', '--fail', '--location', '--silent', '--show-error', '--max-time', '120', '--max-filesize', str(asset['bytes']), asset['url'], '-o', archive], check=True)
        data = archive.read_bytes()
        if len(data) != asset['bytes'] or hashlib.sha256(data).hexdigest() != asset['sha256']:
            raise SystemExit('Tree-sitter download identity differs')
        binary = gzip.decompress(data)
        with destination.open('xb') as output:
            output.write(binary)
        destination.chmod(0o755)
        record = {**asset, 'version': PIN['version'], 'binary_sha256': hashlib.sha256(binary).hexdigest(), 'destination': str(destination)}
        destination.with_suffix('.download.json').write_text(json.dumps(record, indent=2) + '\n')
        print(json.dumps(record))


if __name__ == '__main__': main()
