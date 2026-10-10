"""Producer host facts match the exact prepared-execution field meanings."""
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.qualification_host import SCRATCH, facts, oci_image, text


class HostFactsTests(unittest.TestCase):
    def test_mac_fields_use_the_three_distinct_sysctls(self):
        values={b'kern.osproductversion':'26.1',b'kern.osversion':'25B12',b'kern.osrelease':'25.1.0'}
        with (patch('sys.platform','darwin'),patch('os.uname',return_value=SimpleNamespace(machine='arm64')),
              patch('configuration_host.qualification_host._sysctl',side_effect=values.__getitem__) as observed):
            result=facts('aarch64-apple-darwin',Budget())
        self.assertEqual(result,{'architecture':'aarch64','os':{'name':'macos','version':'26.1','build':'25B12'},
                                 'abi':{'family':'darwin','version':'25.1.0'},'image':None})
        self.assertEqual([row.args[0] for row in observed.call_args_list],list(values))

    def test_linux_fields_keep_kernel_and_actual_gnu_version_separate(self):
        image={'kind':'oci','digest':'1'*64}
        with (patch('sys.platform','linux'),patch('os.uname',return_value=SimpleNamespace(machine='aarch64',release='6.1',version='#1 kernel')),
              patch('configuration_host.qualification_host._glibc',return_value='2.41')):
            result=facts('aarch64-unknown-linux-gnu',Budget(),image)
        self.assertEqual(result['os'],{'name':'linux','version':'6.1','build':'#1 kernel'})
        self.assertEqual(result['abi'],{'family':'gnu','version':'2.41'})
        self.assertIs(result['image'],image)

    def test_exact_oci_image_and_container_identity_is_required(self):
        image={'Id':'sha256:'+'2'*64,'Architecture':'arm64','Os':'linux'}
        container={'Image':image['Id'],'Config':{'Image':'mutable-tag'}}
        self.assertEqual(oci_image(image,container,Budget()),{'kind':'oci','digest':'2'*64})
        for changed in ({**image,'Id':'tag'},{**image,'Architecture':'amd64'},{**image,'Os':'windows'}):
            with self.assertRaises(CaptureError):oci_image(changed,container,Budget())
        with self.assertRaises(CaptureError):oci_image(image,{'Image':'sha256:'+'3'*64},Budget())

    def test_bound_precedes_host_calls_and_invalid_fields_reject(self):
        with patch('os.uname') as call:
            with self.assertRaisesRegex(CaptureError,'metadata limit'):
                facts('aarch64-apple-darwin',Budget(Limits(metadata=SCRATCH-1)))
            call.assert_not_called()
        for value in ('','nul\0here','x'*4097,'\udcff',None):
            with self.assertRaises(CaptureError):text(value)
        with patch('os.uname',return_value=SimpleNamespace(machine='x86_64')):
            with self.assertRaisesRegex(CaptureError,'architecture'):facts('aarch64-apple-darwin',Budget())


if __name__=='__main__':unittest.main()
