import unittest
from query_schedules import parallel

class QueryFixtureTests(unittest.TestCase):
    def test_parallel_request_belongs_only_to_query_header(self):
        text=b'def main() ret List of Int =\n  return from [1] as item\n    then transform each to item + 1 as result\n'
        changed=parallel(text)
        self.assertIn(b'from [1] as item in parallel\n',changed)
        self.assertIn(b'as result\n',changed)
        self.assertEqual(changed.count(b'in parallel'),1)
        self.assertEqual(parallel(changed),changed)
