"""Filesystem fixture selftests touch only per-test owned temporary directories."""
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from m05_filesystem import Fixture, normalized_path, read_regular, verify_receipt


class FilesystemTests(unittest.TestCase):
    def setUp(self):
        self.temporary=tempfile.TemporaryDirectory(prefix='m05-selftest-')
        self.addCleanup(self.temporary.cleanup)
        self.root=Path(self.temporary.name)
        self.fixture=Fixture.create(self.root/'fixture')

    def test_isolated_modes(self):
        other=Fixture.create(self.root/'reference')
        (self.fixture.output/'new').write_bytes(b'new')
        self.assertFalse((other.output/'new').exists())
        self.fixture.preserved();other.preserved()
        self.assertNotEqual(os.stat(self.fixture.input/'nested/input.txt').st_ino,
                            os.stat(other.input/'nested/input.txt').st_ino)

    def test_path_validation(self):
        for value in ('','/abs','..','a/../b','a\x00b','a\\b'):
            with self.assertRaises(ValueError): normalized_path(value)
        self.assertEqual(normalized_path('./nested/./file'),'nested/file')

    def test_receipt_actual_bytes(self):
        path=self.fixture.output/'new'
        value='olá\n'.encode();path.write_bytes(value)
        receipt=dict(path='new',byte_count=len(value),content_hash=hashlib.sha256(value).hexdigest(),persistence='Durable',atomic=True)
        verify_receipt(receipt,path,value,'./new','Durable',True)
        for key,wrong in (('path','wrong'),('byte_count',99),('content_hash','0'*64),('persistence','Written'),('atomic',False)):
            changed=dict(receipt,**{key:wrong})
            with self.assertRaises(AssertionError): verify_receipt(changed,path,value,'new','Durable',True)
        path.write_bytes(b'wrong')
        with self.assertRaises(AssertionError): verify_receipt(receipt,path,value,'new','Durable')

    def test_missing_fields_and_nonregular_targets(self):
        path=self.fixture.input/'nested/input.txt'
        with self.assertRaises(AssertionError): verify_receipt({},path,self.fixture.content,'x','Written')
        for path in (self.fixture.input/'fifo', self.fixture.input/'escape',self.fixture.input/'nested'):
            with self.assertRaises((ValueError,OSError)): read_regular(path)
        with self.assertRaises(ValueError): read_regular(self.fixture.input/'over-limit',256)

    def test_preservation_detects_mutation(self):
        (self.fixture.output/'existing').write_bytes(b'changed')
        with self.assertRaises(AssertionError): self.fixture.preserved()

    def test_manifest_roots_and_modes(self):
        for mode in ('accepted','written','durable'):
            text=self.fixture.manifest(mode,256).read_text()
            self.assertIn('root = "./input"',text)
            self.assertIn('persistence = "'+mode+'"',text)
        with self.assertRaises(ValueError): self.fixture.manifest('fake')
        self.assertTrue((self.fixture.input/'escape').is_symlink())
        self.assertEqual(os.stat(self.fixture.input/'hardlink').st_ino,os.stat(self.fixture.outside/'sentinel').st_ino)


if __name__=='__main__': unittest.main()
