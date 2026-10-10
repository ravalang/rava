"""Source-backed primitive name completeness and descriptor checks."""
from pathlib import Path
import unittest
from package_catalog_contract import CANONICAL_OPERATIONS,SUPPORTED_M03_NAMES,SUPPORTED_M05_NAMES,SUPPORTED_M06_JSON_NAMES,SUPPORTED_M06_TEXT_NAMES,SUPPORTED_M06_MARKUP_NAMES,SUPPORTED_M06_AUDIO_NAMES,SUPPORTED_M06_MAIL_NAMES,SUPPORTED_M06_TASK_NAMES,DEFERRED_EFFECTS,source_names,validate_catalog_entries

class PackageCatalogTests(unittest.TestCase):
    def test_every_expected_name_appears_in_the_normative_library(self):
        root=Path(__file__).resolve().parent.parent
        text=(root/'docs/spec/v0.1/LIBRARY.md').read_text()
        self.assertEqual(source_names(text),set(CANONICAL_OPERATIONS))
        self.assertGreaterEqual(len(CANONICAL_OPERATIONS),70)

    def test_named_labels_are_unique_and_stable(self):
        for name,labels in CANONICAL_OPERATIONS.items():
            self.assertEqual(name,name.strip())
            if labels is not None:self.assertEqual(len(labels),len(set(labels)),name)
        self.assertEqual(CANONICAL_OPERATIONS['replace one'],('in','using','with'))
        self.assertEqual(CANONICAL_OPERATIONS['decode node'],('as','from'))
        self.assertEqual(CANONICAL_OPERATIONS['recent events'],('in','duration','reference'))
        self.assertTrue(SUPPORTED_M03_NAMES<=set(CANONICAL_OPERATIONS))
        self.assertTrue(set(DEFERRED_EFFECTS)<=set(CANONICAL_OPERATIONS))

    def test_catalog_missing_duplicate_and_private_entries_are_rejected(self):
        complete=[{'name':name} for name in CANONICAL_OPERATIONS]
        validate_catalog_entries(complete)
        for entries in [complete[:-1],complete+[complete[0]],complete+[{'name':'_compiler_intrinsic'}],complete+[{}],{}]:
            with self.assertRaises(ValueError):validate_catalog_entries(entries)


class DescriptorContractTests(unittest.TestCase):
    def entries(self):
        from package_catalog_contract import validate_catalog_descriptors
        supported=SUPPORTED_M03_NAMES|SUPPORTED_M05_NAMES|SUPPORTED_M06_JSON_NAMES|SUPPORTED_M06_TEXT_NAMES|SUPPORTED_M06_MARKUP_NAMES|SUPPORTED_M06_AUDIO_NAMES|SUPPORTED_M06_MAIL_NAMES|SUPPORTED_M06_TASK_NAMES|{'map outcomes','process sequentially'}
        result=[]
        for name,labels in CANONICAL_OPERATIONS.items():
            available=name in supported
            result.append(dict(name=name,parameters=[dict(label=label,type='T') for label in labels or ()],
                result='T',signature_details='contract',ownership='consumes owner; exclusive borrow',authority='capability',
                constraints='',effects=sorted({'open stream':{'State'},'next item':{'FileRead','State'},'close stream':{'FileRead','State'},'process until imperfect':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'},'run tasks':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'},'run until imperfect':{'FileRead','FileWrite','Network','Clock','Random','Console','State','Task'}}.get(name,DEFERRED_EFFECTS.get(name,set()))),available=available,
                milestone=('M06' if name in SUPPORTED_M06_JSON_NAMES|SUPPORTED_M06_TEXT_NAMES|SUPPORTED_M06_MARKUP_NAMES|SUPPORTED_M06_AUDIO_NAMES|SUPPORTED_M06_MAIL_NAMES|SUPPORTED_M06_TASK_NAMES else 'M05' if name in SUPPORTED_M05_NAMES else 'M03') if available else 'M06',diagnostic='E_TYPE' if available else 'E_UNAVAILABLE'))
        validate_catalog_descriptors(result)
        return result

    def test_descriptor_contract_rejects_label_effect_availability_and_ownership_drift(self):
        from copy import deepcopy
        from package_catalog_contract import validate_catalog_descriptors
        complete=self.entries()
        for name,field,value in [('as number','parameters',[dict(label='wrong',type='Int')]),
                ('now','effects',[]),('now','authority',''),('as number','available',False),
                ('as number','result',''),('as number','milestone','M05'),
                ('close stream','ownership','shared'),('next item','ownership','shared')]:
            entries=deepcopy(complete)
            next(e for e in entries if e['name']==name)[field]=value
            with self.subTest(name=name,field=field),self.assertRaises(ValueError):validate_catalog_descriptors(entries)

    def test_routine_gate_includes_initialization_privacy_and_module_vocabulary(self):
        from package_smoke import smoke_cases
        names={c.name for c in smoke_cases()}
        self.assertTrue({'constant_closure_capture','constant_forward_closure','constant_generic_capture',
            'constant_cycle_pair','constant_effect_rejected','private_constant_call_access',
            'same_noun_and_rule_names_remain_module_local','core_call_bypasses_local_binding'}<=names)

if __name__=='__main__':unittest.main()
