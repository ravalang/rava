"""Executable-context joins, lazy/weak paths and logical versus physical bounds."""
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.macho import Dependency, MachInfo, LoadedImage, ProcessImages
from configuration_host.macos import ImageInputs
from configuration_host.macos_graph import Image, ImageGraph, MAX_IMAGES, MAX_EDGES

UUID = '11111111-1111-1111-1111-111111111111'


def image(name, dependencies=(), rpaths=(), cached=True):
    return Image(name, cached, MachInfo(name, 'arm64', 'macOS', '27.0', '27.0', UUID,
                                      tuple(Dependency(*d) for d in dependencies), tuple(rpaths)))


def trace(*names):
    return ProcessImages(tuple(LoadedImage(name, UUID) for name in names), ())


class GraphTests(unittest.TestCase):
    def graph(self, *images, limits=None):
        values = {v.path: v for v in images}
        return ImageGraph(Budget(limits), values.get)

    def test_eager_dependency_joins_only_its_originating_process(self):
        a = image('/a', (('/shared', ()),), cached=False)
        b = image('/b', (('/shared', ()),), cached=False)
        shared = image('/shared')
        g = self.graph(a, b, shared)
        g.context(trace('/b', '/shared'), ('/b',))
        with self.assertRaisesRegex(CaptureError, 'executable context'):
            g.context(trace('/a'), ('/a',))

    def test_trace_requires_exact_selected_path_and_uuid(self):
        for changed in (LoadedImage('/a', '22222222-2222-2222-2222-222222222222'), LoadedImage('/other', UUID)):
            g = self.graph(image('/a', cached=False))
            with self.assertRaises(CaptureError):
                g.context(ProcessImages((changed,), ()), ('/a',))
        g = ImageGraph(Budget(), lambda _: image('/other'))
        with self.assertRaisesRegex(CaptureError, 'pathname or UUID'):
            g.context(trace('/a'), ('/a',))

    def test_lazy_dependency_captures_its_untraced_transitive_closure(self):
        g = self.graph(image('/a', (('/lazy', ('lazy-load',)),), cached=False),
                       image('/lazy', (('/transitive', ()),)), image('/transitive'))
        g.context(trace('/a'), ('/a',))
        self.assertEqual([v.path for v in g.files], ['/a', '/lazy', '/transitive'])
        self.assertEqual(g.depth(), 2)
        g.context(trace('/a', '/lazy', '/transitive'), ('/a',))
        bad = ProcessImages((LoadedImage('/a', UUID), LoadedImage('/lazy', '22222222-2222-2222-2222-222222222222')), ())
        with self.assertRaisesRegex(CaptureError, 'UUID'): g.context(bad, ('/a',))

    def test_supplemental_roots_walk_their_declared_closure(self):
        g = self.graph(image('/clang', cached=False),
                       image('/libLTO', (('/dependency', ()),), cached=False),
                       image('/dependency'))
        c = g.context(trace('/clang'), ('/clang',), ('/libLTO',))
        self.assertEqual([g.files[i].path for i in c.supplemental], ['/libLTO'])
        self.assertIn('/dependency', [v.path for v in g.files])
        self.assertEqual(g.depth(), 2)

    def test_weak_lazy_presence_and_absence_are_retained(self):
        for present in (False, True):
            values = [image('/a', (('/optional', ('weak-lazy-load',)),), cached=False)]
            if present: values.append(image('/optional'))
            g = self.graph(*values)
            c = g.context(trace('/a'), ('/a',))
            self.assertEqual(c.resolutions[0].attempted, ('/optional',))
            self.assertEqual(bool(c.resolutions[0].candidates), present)

    def test_ordered_rpath_absence_and_inherited_loader_context(self):
        g = self.graph(image('/bin/main', (('/plugins/a', ()),), ('@executable_path/../libs',), False),
                       image('/plugins/a', (('@rpath/lib', ()),), ('/missing',), False),
                       image('/bin/../libs/lib'))
        c = g.context(trace('/bin/main', '/plugins/a', '/bin/../libs/lib'), ('/bin/main',))
        row = next(r for r in c.resolutions if r.requested == '@rpath/lib')
        self.assertEqual(row.attempted, ('/missing/lib', '/bin/../libs/lib'))

    def test_different_executables_resolve_same_install_name_in_their_context(self):
        g = self.graph(image('/one/a', (('@rpath/lib', ()),), ('@executable_path',), False),
                       image('/two/a', (('@rpath/lib', ()),), ('@executable_path',), False),
                       image('/one/lib'), image('/two/lib'))
        # The supported runpath form has a slash, preserving the explicit base.
        for idx in (0, 1):
            v = g.select(['/one/a','/two/a'][idx]); g.select.__self__[v.path] = replace(v, info=replace(v.info, rpaths=('@executable_path/',)))
        first = g.context(trace('/one/a', '/one/lib'), ('/one/a',))
        second = g.context(trace('/two/a', '/two/lib'), ('/two/a',))
        self.assertNotEqual(first.resolutions[0].candidates, second.resolutions[0].candidates)

    def test_cached_cycles_and_long_logical_chain_are_one_physical_input(self):
        values = [image('/main', (('/c0', ()),), cached=False)]
        values += [image(f'/c{i}', ((f'/c{(i+1)%100}', ('upward', 'delay-init')),)) for i in range(100)]
        g = self.graph(*values)
        g.context(trace(*(v.path for v in values)), ('/main',))
        self.assertEqual(g.depth(), 2)
        self.assertEqual(len(g.files), 101)
        self.assertEqual(g.edge_count, 101)

    def test_cache_physical_cache_edges_remain_and_physical_depth_rejects(self):
        g = self.graph(image('/main', (('/cache-a', ()),), cached=False),
                       image('/cache-a', (('/physical', ()),)),
                       image('/physical', (('/cache-b', ()),), cached=False), image('/cache-b'))
        g.context(trace('/main', '/cache-a', '/physical', '/cache-b'), ('/main',))
        self.assertEqual(g.depth(), 3)
        values = [image(f'/p{i}', ((f'/p{i+1}', ()),) if i < 64 else (), cached=False) for i in range(65)]
        g = self.graph(*values)
        with self.assertRaisesRegex(CaptureError, 'depth exceeds'):
            g.context(trace(*(v.path for v in values)), ('/p0',))

    def test_logical_nodes_and_edges_have_independent_exact_limits(self):
        g = self.graph(*(image(f'/c{i}') for i in range(MAX_IMAGES+1)))
        for i in range(MAX_IMAGES): g._node(f'/c{i}')
        with self.assertRaisesRegex(CaptureError, 'logical image'): g._node(f'/c{MAX_IMAGES}')
        g = self.graph(image('/main', (('/child', ()),)), image('/child'))
        g.edge_count = MAX_EDGES-1
        g.context(trace('/main', '/child'), ('/main',))
        self.assertEqual(g.edge_count, MAX_EDGES)
        g.context(replace(trace('/main', '/child'), delayed=('/child',)), ('/main',))
        self.assertEqual(g.edge_count, MAX_EDGES)
        g.select.__self__['/other'] = image('/other', (('/child', ()),))
        with self.assertRaisesRegex(CaptureError, 'edge limit'):
            g.context(trace('/other', '/child'), ('/other',))

    def test_distinct_contexts_share_only_complete_equal_rows(self):
        g = self.graph(image('/a', (('/shared', ()),)), image('/b', (('/shared', ()),)),
                       image('/shared', (('/child', ()),)), image('/child'))
        first = g.context(trace('/a', '/shared', '/child'), ('/a',))
        second = g.context(trace('/b', '/shared', '/child'), ('/b',))
        self.assertIs(first.resolutions[1], second.resolutions[1])
        self.assertIsNot(first.resolutions[0], second.resolutions[0])
        self.assertEqual(g.edge_count, 3)
        with self.assertRaisesRegex(CaptureError, 'executable context'):
            g.context(trace('/b', '/shared'), ('/b',))

    def test_shared_parent_keeps_distinct_inherited_candidate_order(self):
        g = self.graph(image('/a', (('/shared', ()),), ('/one',)),
                       image('/b', (('/shared', ()),), ('/two',)),
                       image('/shared', (('@rpath/child', ()),)),
                       image('/one/child'), image('/two/child'))
        first = g.context(trace('/a', '/shared', '/one/child'), ('/a',))
        second = g.context(trace('/b', '/shared', '/two/child'), ('/b',))
        self.assertIsNot(first.resolutions[1], second.resolutions[1])
        self.assertNotEqual(first.resolutions[1].attempted, second.resolutions[1].attempted)

    def test_repeated_rows_keep_bounded_traversal_and_hash_work(self):
        def run(maximum=None):
            g = self.graph(image('/main', (('/child', ()),)), image('/child'),
                           limits=Limits(namespace_work=maximum) if maximum else None)
            g.context(trace('/main', '/child'), ('/main',))
            before = g.budget.compared
            g.context(replace(trace('/main', '/child'), delayed=('/child',)), ('/main',))
            self.assertGreater(g.budget.compared, before)
            self.assertEqual(g.edge_count, 1)
            return g.budget.compared
        exact = run()
        self.assertEqual(run(exact), exact)
        with self.assertRaisesRegex(CaptureError, 'comparison limit'): run(exact-1)

    def test_only_canonical_cache_edges_reuse_the_captured_resolution(self):
        for parent_cached, child_cached, requested, expected in (
                (True, True, '/child', 2), (False, True, '/child', 3),
                (True, False, '/child', 3), (True, True, '/alias', 3),
                (True, True, '@loader_path/child', 3)):
            parent = image('/main', ((requested, ()),), cached=parent_cached)
            child = image('/child', cached=child_cached)
            calls = []
            def select(name):
                calls.append(name)
                return parent if name == '/main' else child
            g = ImageGraph(Budget(), select)
            first = g.context(trace('/main', '/child'), ('/main',))
            calls.clear()
            second = g.context(replace(trace('/main', '/child'), delayed=('/child',)), ('/main',))
            self.assertEqual(len(calls), expected, (parent_cached, child_cached, requested))
            self.assertIs(first.resolutions[0], second.resolutions[0])
            with self.assertRaisesRegex(CaptureError, 'executable context'):
                g.context(trace('/main'), ('/main',))

    def test_identical_process_maps_reuse_the_complete_context(self):
        g = self.graph(image('/main', (('/child', ()),)), image('/child'))
        first = g.context(trace('/main', '/child'), ('/main',))
        before = g.edge_count
        self.assertIs(g.context(trace('/main', '/child'), ('/main',)), first)
        self.assertEqual(g.edge_count, before)

    def test_exact_combined_metadata_peak_and_one_byte_short(self):
        def run(limits=None):
            g = self.graph(image('/main', (('/cached', ()),), cached=False), image('/cached'), limits=limits)
            g.context(trace('/main', '/cached'), ('/main',))
            g.context(replace(trace('/main', '/cached'), delayed=('/cached',)), ('/main',))
            return g
        peak = run().budget.peak
        self.assertEqual(run(Limits(metadata=peak)).depth(), 2)
        with self.assertRaisesRegex(CaptureError, 'metadata'): run(Limits(metadata=peak-1))


class InputTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(); self.base = Path(self.temp.name).resolve()
        self.root = Root(self.base); self.members = set()
        self.cache = SimpleNamespace(root=self.root, budget=self.root.budget, membership=lambda p: p in self.members, canonical=lambda p: p if p in self.members else None, verify=lambda: None)
        self.inputs = ImageInputs(self.root, self.cache, lambda p: image(p).info)
    def tearDown(self): self.root.close(); self.temp.cleanup()

    def test_absence_appearance_and_missing_parent_replacement_invalidate(self):
        name = str(self.base/'missing/lib.dylib')
        self.assertIsNone(self.inputs.select(name))
        self.inputs.replay()
        (self.base/'missing').mkdir()
        with self.assertRaises(CaptureError): self.inputs.replay()

    def test_absence_entering_cache_invalidates_replay(self):
        name = str(self.base/'optional')
        self.inputs.select(name); self.members.add(name)
        with self.assertRaisesRegex(CaptureError, 'entered the shared cache'): self.inputs.replay()

    def test_alias_precedes_parent_for_present_and_absent_inputs(self):
        (self.base/'deep/child').mkdir(parents=True)
        (self.base/'deep/lib').write_bytes(b'macho')
        (self.base/'alias').symlink_to('deep/child')
        selected = self.inputs.select(str(self.base)+'/alias/../lib')
        self.assertEqual(selected.path, str(self.base/'deep/lib'))
        self.assertIsNone(self.inputs.select(str(self.base)+'/alias/../missing'))
        self.assertEqual(self.inputs.absences, {str(self.base/'deep/missing')})
        (self.base/'alias').unlink(); (self.base/'alias').symlink_to('deep')
        with self.assertRaises(CaptureError): self.inputs.replay()

    def test_generated_program_keeps_a_separate_inventory_root(self):
        directory = self.base/'program'; directory.mkdir()
        target = directory/'app'; target.write_bytes(b'app'); target.chmod(0o755)
        with Root(directory, self.root.budget) as generated:
            self.inputs.generated_file(generated, str(target))
            self.assertEqual(self.inputs.select(str(target)).path, str(target))
            self.assertEqual(set(generated.files), {'app'})
            self.assertEqual(self.root.files, {})
            self.inputs.replay()

    def test_selected_physical_input_keeps_its_file_identity(self):
        target = self.base/'physical'; target.write_bytes(b'bytes')
        name = str(target); self.members.add(name)
        self.inputs = ImageInputs(self.root, self.cache, lambda p: image(p).info, (name,))
        self.assertFalse(self.inputs.select(name).cached)
        self.assertEqual(self.root.files['physical']['length'], 5)
        self.inputs.replay()

    def test_cache_alias_joins_canonical_path_and_replays_exact_mapping(self):
        alias = str(self.base/'alias'); target = str(self.base/'canonical')
        self.members.update((alias,target))
        mappings = {alias:target,target:target}
        self.cache.canonical = mappings.get
        self.assertEqual(self.inputs.select(alias).path, target)
        self.assertEqual(self.inputs.cache_names, {alias:target})
        self.inputs.replay()
        mappings[alias] = alias
        with self.assertRaisesRegex(CaptureError, 'mapping changed'): self.inputs.replay()

    def test_changed_cache_membership_during_inspection_rejects(self):
        name = str(self.base/'cached'); self.members.add(name)
        def changed(p): self.members.clear(); return image(p).info
        self.inputs.describe = changed
        with self.assertRaisesRegex(CaptureError, 'membership changed'): self.inputs.select(name)


if __name__ == '__main__': unittest.main()
