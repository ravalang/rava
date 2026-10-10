"""Normalized tool output fixtures for bounded native dependency discovery."""
import hashlib
import json
from pathlib import Path
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.libraries import gnu_inputs, tapi_dependencies


STUB = b"""--- !tapi-tbd
tbd-version:     4
targets:         [ x86_64-macos, arm64e-macos ]
install-name:    '/usr/lib/libSystem.B.dylib'
current-version: 1359
reexported-libraries:
  - targets:         [ arm64e-macos ]
    libraries:       [ '/usr/lib/system/libcache.dylib',
                       '/usr/lib/libiconv.2.dylib' ]
  - targets:         [ x86_64-macos ]
    libraries:       [ '/usr/lib/intel.dylib' ]
exports:
  - targets:         [ arm64e-macos ]
    symbols:         [ _mach_init_routine, 'symbol,with,commas', 'it''s a symbol' ]
--- !tapi-tbd
tbd-version:     4
targets:         [ arm64e-macos ]
install-name:    '/usr/lib/system/libcache.dylib'
parent-umbrella:
  - targets:         [ arm64e-macos ]
    umbrella:        System
exports:
  - targets:         [ arm64e-macos ]
    symbols:         [ _cache_create ]
...
"""


class LibraryDependencyTests(unittest.TestCase):
    def tapi(self, raw=STUB, budget=None):
        return tapi_dependencies(raw, ("arm64-macos", "arm64e-macos"), budget or Budget())

    def test_embedded_sdk_install_names_satisfy_their_own_reexports(self):
        result = self.tapi()
        self.assertEqual(result.provided, (("arm64e-macos", "/usr/lib/libSystem.B.dylib"), ("arm64e-macos", "/usr/lib/system/libcache.dylib")))
        self.assertEqual(result.required, (("arm64e-macos", "/usr/lib/libiconv.2.dylib"),))
        self.assertEqual(result.reexported, (("arm64e-macos", "/usr/lib/libiconv.2.dylib"),
                                            ("arm64e-macos", "/usr/lib/system/libcache.dylib")))

    def test_retained_sdk_and_glibc_files_match_their_source_records(self):
        root = Path(__file__).parent / "fixtures/configuration-host"
        records = json.loads((root / "SOURCES.json").read_bytes())
        for row in records["files"]:
            raw = (root / row["file"]).read_bytes()
            self.assertEqual(len(raw), row["bytes"])
            self.assertEqual(hashlib.sha256(raw).hexdigest(), row["sha256"])
        sdk = self.tapi((root / "macos-libiconv.tbd").read_bytes())
        self.assertEqual(sdk.provided, (("arm64e-macos", "/usr/lib/libiconv.2.dylib"),))
        self.assertEqual(sdk.required, (("arm64e-macos", "/usr/lib/libcharset.1.dylib"),))
        linux = gnu_inputs((root / "linux-libc.ld").read_bytes(), Budget())
        self.assertEqual([(r.name, r.as_needed) for r in linux], [
            ("/lib/aarch64-linux-gnu/libc.so.6", False),
            ("/usr/lib/aarch64-linux-gnu/libc_nonshared.a", False),
            ("/lib/ld-linux-aarch64.so.1", True),
        ])

    def test_architecture_selection_and_complete_known_rows(self):
        result = tapi_dependencies(STUB, ("x86_64-macos",), Budget())
        self.assertEqual(result.provided, (("x86_64-macos", "/usr/lib/libSystem.B.dylib"),))
        self.assertEqual(result.required, (("x86_64-macos", "/usr/lib/intel.dylib"),))
        with self.assertRaisesRegex(CaptureError, "architecture"):
            tapi_dependencies(STUB, ("arm64-ios",), Budget())

    def test_embedded_satisfaction_retains_the_required_architecture(self):
        raw = b"""--- !tapi-tbd
tbd-version: 4
targets: [ arm64-macos, arm64e-macos ]
install-name: '/root.dylib'
reexported-libraries:
  - targets: [ arm64-macos ]
    libraries: [ '/child.dylib' ]
--- !tapi-tbd
tbd-version: 4
targets: [ arm64e-macos ]
install-name: '/child.dylib'
"""
        self.assertEqual(self.tapi(raw).required, (("arm64-macos", "/child.dylib"),))
        with self.assertRaisesRegex(CaptureError, "absent from its document"):
            self.tapi(raw.replace(b"targets: [ arm64-macos, arm64e-macos ]", b"targets: [ arm64e-macos ]", 1))
        with self.assertRaisesRegex(CaptureError, "bounded and unique"):
            self.tapi(raw.replace(b"targets: [ arm64-macos ]", b"targets: [ arm64-macos, arm64-macos ]"))

    def test_unknown_fields_versions_aliases_and_paths_reject(self):
        for bad in [
            STUB.replace(b"tbd-version:     4", b"tbd-version:     5", 1),
            STUB.replace(b"current-version: 1359", b"new-dependency-kind: [ '/hidden' ]"),
            STUB.replace(b"umbrella:        System", b"umbrella:        *unknown"),
            STUB.replace(b"'/usr/lib/libiconv.2.dylib'", b"'/usr/../lib/libiconv.2.dylib'"),
            STUB.replace(b"symbols:         [ _cache_create ]", b"mystery: [ _cache_create ]"),
            STUB.replace(b"current-version: 1359", b"targets: [ arm64-macos ]"),
            STUB + b"--- !tapi-tbd\n",
            STUB.replace(b"symbols:         [ _cache_create ]", b"symbols: |\n      _cache_create"),
        ]:
            with self.assertRaises(CaptureError, msg=repr(bad[:120])):
                self.tapi(bad)

    def test_malformed_lists_quotes_documents_and_token_bounds(self):
        for bad in [
            STUB.replace(b"[ _cache_create ]", b"[ _cache_create, ]"),
            STUB.replace(b"[ _cache_create ]", b"[ [ _cache_create ] ]"),
            STUB.replace(b"[ _cache_create ]", b"[ 'unfinished ]"),
            STUB.replace(b"[ _cache_create ]", b"[ 'unfinished\n       multiline' ]"),
            STUB.replace(b"[ _cache_create ]", b"[ " + b"x" * 4097 + b" ]"),
            STUB.replace(b"[ _cache_create ]", b"[ " + b"x," * 65_536 + b"x ]"),
            STUB.replace(b"    symbols:         [ _cache_create ]", b""),
        ]:
            with self.assertRaises(CaptureError): self.tapi(bad)
        unique = b"--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64e-macos ]\ninstall-name: '/lib%s'\n"
        with self.assertRaisesRegex(CaptureError, "document limit"):
            self.tapi(b"".join(unique % str(n).encode() for n in range(257)))

    def test_tapi_exact_metadata_and_retained_output(self):
        budget = Budget()
        self.tapi(budget=budget)
        self.assertGreater(budget.retained, 0)
        self.assertLess(budget.retained, budget.peak)
        self.tapi(budget=Budget(Limits(metadata=budget.peak)))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            self.tapi(budget=Budget(Limits(metadata=budget.peak - 1)))
        with self.assertRaisesRegex(CaptureError, "record"):
            self.tapi(budget=Budget(Limits(records=2)))
        many_lines = b"x\n" * 10_000
        with self.assertRaisesRegex(CaptureError, "metadata"):
            self.tapi(many_lines, Budget(Limits(metadata=20 * len(many_lines) + 128 * 1024)))

    def test_glibc_script_preserves_order_and_as_needed(self):
        raw = b'''/* GNU ld script
Use the shared library, and some functions from the static library. */
OUTPUT_FORMAT(elf64-littleaarch64)
GROUP ( /lib/aarch64-linux-gnu/libc.so.6 /usr/lib/aarch64-linux-gnu/libc_nonshared.a AS_NEEDED ( /lib/ld-linux-aarch64.so.1 ) )
INPUT ( -lm -l:exact.so "path with spaces.a" =/usr/lib/sysroot.a )
'''
        rows = gnu_inputs(raw, Budget())
        self.assertEqual([(r.kind, r.name, r.as_needed) for r in rows], [
            ("path", "/lib/aarch64-linux-gnu/libc.so.6", False),
            ("path", "/usr/lib/aarch64-linux-gnu/libc_nonshared.a", False),
            ("path", "/lib/ld-linux-aarch64.so.1", True),
            ("library", "m", False), ("file", "exact.so", False),
            ("path", "path with spaces.a", False), ("path", "=/usr/lib/sysroot.a", False),
        ])

    def test_gnu_unknown_directives_paths_and_incomplete_inputs_reject(self):
        for raw in [b"SEARCH_DIR(/ambient) INPUT(-lm)", b"INCLUDE other.ld", b"GROUP(../outside.a)",
                    b"GROUP(/lib//bad.a)", b"INPUT(*.o)", b"GROUP(-l../bad)", b"GROUP(@list)",
                    b"OUTPUT_FORMAT() GROUP(-lm)", b"OUTPUT_FORMAT(a,b,c) GROUP(-lm)",
                    b"INPUT('unfinished)", b"/* unfinished", b"GROUP(-lm", b"AS_NEEDED(-lm)",
                    b"INPUT(abc$(hidden))", b"GROUP(-lm) HIDDEN(-lx)"]:
            with self.assertRaises(CaptureError, msg=repr(raw)):
                gnu_inputs(raw, Budget())

    def test_gnu_depth_token_and_exact_metadata_boundaries(self):
        raw = b"GROUP(" + b"AS_NEEDED(" * 63 + b"-lm" + b")" * 64
        self.assertEqual(gnu_inputs(raw, Budget())[0].name, "m")
        with self.assertRaisesRegex(CaptureError, "depth"):
            gnu_inputs(b"GROUP(" + b"AS_NEEDED(" * 64 + b"-lm" + b")" * 65, Budget())
        with self.assertRaisesRegex(CaptureError, "token"):
            gnu_inputs(b"INPUT(" + b"x " * 65_536 + b")", Budget(Limits(metadata=64*1024*1024, records=100_000)))
        budget = Budget()
        gnu_inputs(raw, budget)
        gnu_inputs(raw, Budget(Limits(metadata=budget.peak)))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            gnu_inputs(raw, Budget(Limits(metadata=budget.peak - 1)))


if __name__ == "__main__": unittest.main()
