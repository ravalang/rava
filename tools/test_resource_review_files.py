"""Filesystem fixture integrity, grammar and byte-count expectations."""
from pathlib import Path
import hashlib
import tempfile
import unittest
from functional_oracle import check_spec
from resource_review_files import file_cases,CONTENT,CONTENT_BYTES,CONTENT_HASH,OLD_BYTES
from resource_review_file_qualification import FileQualification

class FileReviewTests(unittest.TestCase):
    def test_all_programs_parse(self):
        parser=check_spec.create_parser()
        for case in file_cases():
            with self.subTest(case=case.name):check_spec.parse_source(parser,'domain Application\n'+case.source)

    def test_case_names_are_unique(self):
        rows=file_cases();self.assertEqual(len(rows),23);self.assertEqual(len(rows),len({c.name for c in rows}))

    def test_content_uses_utf8_byte_count(self):
        self.assertEqual(CONTENT.encode(),CONTENT_BYTES)
        self.assertGreater(len(CONTENT_BYTES),len(CONTENT))
        self.assertEqual(hashlib.sha256(CONTENT_BYTES).hexdigest(),CONTENT_HASH)

    def test_fixture_resources_stay_inside_temporary_directory(self):
        with tempfile.TemporaryDirectory() as folder:
            q=FileQualification(Path(__file__),Path(__file__),Path(folder)/'report.json',profile='fixtures',timeout=5,seed=1,generated=0,malformed=0)
            for case in file_cases():
                manifest,root,external,unrelated=q.fixture(case,Path(folder)/case.name)
                self.assertTrue(manifest.is_file());self.assertTrue(root.is_dir())
                self.assertEqual(external.read_bytes(),OLD_BYTES)
                self.assertEqual((unrelated/'result.bin').read_bytes(),b'cwd sentinel')
                if case.setup=='fifo':self.assertTrue((root/'result.bin').exists())
                if case.setup in ['hardlink','replace_hardlink']:
                    self.assertEqual(external.stat().st_ino,(root/'result.bin').stat().st_ino)

if __name__=='__main__':unittest.main()
