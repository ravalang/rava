import hashlib
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent / 'native_host'))
import setup_trust_root  # noqa: E402


def canonical(value):
    return setup_trust_root.canonical(value)


class TrustRootSetup(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        base = Path(self.directory.name)
        self.xcode = base / 'xcode'
        for relative in ('usr/bin/ar', 'usr/bin/clang', 'usr/bin/libtool', 'usr/lib/libLTO.dylib'):
            path = self.xcode / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(relative.encode())
            os.chmod(path, 0o755)
        self.rust = base / 'rust'
        for relative in ('bin/cargo', 'bin/rustc', 'lib/librustc_driver.dylib',
                         'lib/rustlib/aarch64-apple-darwin/lib/libstd.rlib'):
            path = self.rust / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(relative.encode())
            os.chmod(path, 0o755)
        self.sdk = base / 'sdk'
        self.sdk.mkdir()
        self.adapter_sdk = base / 'adapter-sdk'
        (self.adapter_sdk / 'crates/rava-runtime').mkdir(parents=True)
        (self.adapter_sdk / 'crates/rava-runtime/Cargo.toml').write_text('[package]\n')
        (self.adapter_sdk / 'Cargo.lock').write_text('version = 4\n')
        self.publication = base / 'publication'
        (self.publication / 'objects').mkdir(parents=True)
        cc = canonical({'schema': 'rava.native-tool-inventory', 'key': 'cc'})
        sysroot = canonical({'schema': 'rava.tool-data-inventory', 'role': 'sysroot'})
        self.cc = hashlib.sha256(cc).hexdigest()
        self.sysroot = hashlib.sha256(sysroot).hexdigest()
        image = canonical({'schema': 'rava.target-image', 'sysroot': self.sysroot})
        image_digest = hashlib.sha256(image).hexdigest()
        for name, data in ((self.cc, cc), (self.sysroot, sysroot), (image_digest, image)):
            (self.publication / 'objects' / name).write_bytes(data)
        (self.publication / 'catalog.json').write_text(json.dumps({'rows': [{
            'target': 'aarch64-apple-darwin', 'profile': 'development',
            'toolchain': {'native_tools': [{'key': 'cc', 'digest': self.cc}], 'target_image': image_digest}}]}))
        self.root = base / 'trust'

    def tearDown(self):
        self.directory.cleanup()

    def run_setup(self, *extra):
        return setup_trust_root.main([
            '--root', str(self.root), '--publication', str(self.publication),
            '--xcode-toolchain', str(self.xcode), '--sdk', str(self.sdk),
            '--rust-toolchain', str(self.rust), '--adapter-sdk', str(self.adapter_sdk), *extra])

    def test_records_are_canonical_owner_only_and_name_the_catalog_cc(self):
        self.assertEqual(self.run_setup(), 0)
        tools = json.loads((self.root / 'native-tools.json').read_bytes())
        self.assertEqual([tool['key'] for tool in tools['tools']], ['ar', 'cc', 'cxx', 'ranlib'])
        self.assertEqual(tools['tools'][1]['inventory'], self.cc)
        self.assertEqual(tools['sysroot']['inventory'], self.sysroot)
        sdk = json.loads((self.root / 'inventories' / f"{tools['sdk']['inventory']}.json").read_bytes())
        self.assertEqual([f['path'] for f in sdk['files']], ['Cargo.lock', 'crates/rava-runtime/Cargo.toml'])
        self.assertEqual(sdk['contract'], 1)
        for path in self.root.rglob('*.json'):
            data = path.read_bytes()
            self.assertEqual(data, canonical(json.loads(data)), path)
            if path.parent.name == 'inventories':
                self.assertEqual(path.stem, hashlib.sha256(data).hexdigest(), path)
        for path in [self.root, *self.root.rglob('*')]:
            self.assertFalse(path.stat().st_mode & (stat.S_IWGRP | stat.S_IWOTH), path)
        policy = json.loads((self.root / 'policy.json').read_bytes())
        self.assertEqual(policy['authority'], 'ravalang')
        self.assertEqual(policy['trusted_admissions'], [])
        self.assertEqual(sorted(path.name for path in self.root.iterdir()),
                         ['inventories', 'native-tools.json', 'policy.json'])
        rust = json.loads((self.root / 'inventories' / f"{tools['rust_toolchain']['inventory']}.json").read_bytes())
        self.assertIn('lib/rustlib/aarch64-apple-darwin/lib/libstd.rlib', [f['path'] for f in rust['files']])


if __name__ == '__main__':
    unittest.main()
