"""Independent driver text and path-mapping fixtures."""
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.plans import command, driver_commands, requests


class DriverPlanTests(unittest.TestCase):
    def setUp(self):
        self.slots = {"/stage/module.ll":"source", "/stage/module.o":"object", "/release/runtime.a":"runtime", "/stage/application":"output"}
        self.files = []
        self.directories = []
    def file(self, path, executable=False):
        self.files.append((path, executable))
        return {"inventory":"a"*64,"path":path.removeprefix("/")}
    def directory(self, path, role):
        self.directories.append((path, role))
        return {"inventory":"b"*64,"path":path.removeprefix("/"),"role":role}
    def test_quoted_driver_expansion_preserves_arguments(self):
        raw = b'Apple clang version 21\nTarget: arm64-apple-darwin27\nThread model: posix\nInstalledDir: /Tool Chain/bin\n "/Tool Chain/bin/clang" "-cc1" "-main-file-name" "module.ll" "-o" "/stage/module.o" "/stage/module.ll"\n'
        values = driver_commands(raw, Budget())
        self.assertEqual(values[0][0], "/Tool Chain/bin/clang")
        self.assertEqual(values[0][-1], "/stage/module.ll")
        self.assertEqual(len(values), 1)
    def test_compile_slots_sdk_file_resource_and_fixed_cwd(self):
        args = ["/tool/clang", "-cc1", "-resource-dir", "/tool/resource", "-fdepfile-entry=/sdk/SDKSettings.json", "-fdebug-compilation-dir=/", "-o", "/stage/module.o", "/stage/module.ll"]
        result = command(args, self.slots, self.file, self.directory, Budget())
        self.assertEqual(self.files, [("/tool/clang",True),("/sdk/SDKSettings.json",False)])
        self.assertEqual(self.directories, [("/tool/resource","resource")])
        self.assertEqual(result["arguments"][-1], {"slot":"source"})
        self.assertEqual(result["arguments"][-2], {"slot":"object"})
        self.assertIn("prefixed_path", result["arguments"][3])
    def test_link_requests_and_directory_roles_preserve_order(self):
        args = ["/tool/ld", "-syslibroot", "/sdk", "-L/extra", "-F/frameworks", "-lto_library", "/tool/libLTO.dylib", "-liconv", "-lSystem", "-l:explicit.a", "-framework", "AppKit", "/stage/module.o", "/release/runtime.a", "-o", "/stage/application"]
        result = command(args, self.slots, self.file, self.directory, Budget())
        self.assertEqual(requests(args, Budget()), [{"library":"iconv"},{"library":"System"},{"file":"explicit.a"},{"framework":"AppKit"}])
        self.assertEqual([role for _,role in self.directories], ["sysroot","library-search","framework-search"])
        self.assertEqual(result["arguments"][-1], {"slot":"output"})
    def test_unknown_path_forms_and_missing_operands_reject(self):
        for args in [["-isysroot/sdk"],["-Lrelative"],["-resource-dir"],["--new-path=/ambient"],["@args"],["-fdebug-compilation-dir=/project"]]:
            with self.assertRaises(CaptureError, msg=repr(args)):
                command(["/tool/clang", *args], self.slots, self.file, self.directory, Budget())
    def test_output_diagnostics_quoting_counts_and_query_names_reject(self):
        for raw in [b'clang: error: failed\n',b' "/clang" "unfinished\n',b' "clang" "-c"\n',b' \xff\n',b'']:
            with self.assertRaises(CaptureError): driver_commands(raw, Budget())
        for args in [["ld","-l"],["ld","-l../escape"],["ld","-framework","A/B"]]:
            with self.assertRaises(CaptureError): requests(args, Budget())
        with self.assertRaises(CaptureError): driver_commands(b' "/clang"\n' * 17, Budget())
        with self.assertRaises(CaptureError): driver_commands(b' "/clang" "' + b'x'*4097 + b'"\n', Budget())
        with self.assertRaises(CaptureError): driver_commands(b' "/clang" ' + b'"x" '*4096, Budget())
    def test_mapping_and_query_scratch_are_admitted_before_callbacks(self):
        budget = Budget(Limits(metadata=6 * 4096 + 511))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            command(["/tool/clang", "-L/" + "a" * 4000], self.slots, self.file, self.directory, budget)
        self.assertEqual(self.files, [])
        self.assertEqual(self.directories, [])
        with self.assertRaisesRegex(CaptureError, "metadata"):
            requests(["/tool/ld", "-lA"], Budget(Limits(metadata=6 * 4096 + 511)))

    def test_decoder_metadata_exact_boundary(self):
        raw = b' "/clang" "-o" "/stage/module.o"\n'
        budget = Budget()
        driver_commands(raw, budget)
        driver_commands(raw, Budget(Limits(metadata=budget.peak)))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            driver_commands(raw, Budget(Limits(metadata=budget.peak-1)))


if __name__ == "__main__": unittest.main()
