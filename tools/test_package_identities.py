"""Independent interface metamorphisms and strict lock observations."""
from dataclasses import replace
import hashlib
import unittest
from functional_oracle import check_spec
from package_identity_cases import baseline,identity_cases
from package_lock_qualification import module_identity,Failure

class PackageIdentityTests(unittest.TestCase):
    def test_identity_cases_have_unique_valid_sources(self):
        cases=identity_cases();self.assertEqual(len(cases),18);self.assertEqual(len({c.name for c in cases}),18)
        parser=check_spec.create_parser()
        for case in cases:
            for path,text in case.revised.files.items():
                if path.endswith('.rava'):
                    with self.subTest(case=case.name,path=path):check_spec.parse_source(parser,text)

    def test_identity_cases_target_changed_source_and_explicit_interface_expectation(self):
        original=baseline()
        for case in identity_cases():
            path=case.observed_module+'.rava'
            revised=next(text for name,text in case.revised.files.items() if name.endswith('.rava') and ('domain '+case.observed_module+'\n') in text)
            self.assertEqual(original.files[path]==revised,case.source_equal,case.name)
            self.assertIsInstance(case.interface_equal,bool)
        self.assertGreater(sum(c.interface_equal for c in identity_cases()),5)
        self.assertGreater(sum(not c.interface_equal for c in identity_cases()),5)

    def test_module_hashes_require_unique_module_and_real_digests(self):
        sha='a'*64;interface='b'*64
        self.assertEqual(module_identity({'modules':{'Library':{'source_hash':sha,'interface_hash':interface}}},'Library'),(sha,interface))
        with self.assertRaises(Failure):module_identity({'modules':[{'name':'Library','source_hash':sha,'interface_hash':interface}]},'Library')
        for data in [{},{'modules':[]},{'modules':{'Other':{}}},{'modules':{'Library':{'source_hash':'wrong','interface_hash':interface}}},{'modules':[{'name':'Library'},{'name':'Library'}]}]:
            with self.assertRaises(Failure):module_identity(data,'Library')

if __name__=='__main__':unittest.main()
