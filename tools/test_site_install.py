"""Tests of the site's installer (Design 134 decision 9) against a local server and a stub uname."""
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import io
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import threading
import unittest

INSTALLER = Path(__file__).resolve().parent.parent / 'site/install/install.sh'
TARGET = 'aarch64-apple-darwin'


def release_archive(version, corrupt_sums=False, broken=False):
    """A tar.gz shaped like a Rava release: one folder with bin/ and SHA256SUMS."""
    name = f'rava-{version}-{TARGET}'
    # `rava where` prints the path it was started from, as the real rava uses it to find its runtime.
    rava = '#!/bin/sh\nexit 3\n' if broken else f'#!/bin/sh\n[ "$1" = where ] && {{ echo "$0"; exit; }}\necho "rava {version}" "$@"\n'
    files = {'bin/rava': rava, 'bin/rava-lsp': '#!/bin/sh\necho lsp\n'}
    sums = ''.join(f'{hashlib.sha256(text.encode()).hexdigest()}  {path}\n' for path, text in files.items())
    if corrupt_sums:
        sums = sums.replace(sums[:8], '00000000', 1)
    files['SHA256SUMS'] = sums
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode='w:gz') as archive:
        for path, text in files.items():
            data = text.encode()
            info = tarfile.TarInfo(f'{name}/{path}')
            info.size = len(data)
            info.mode = 0o755 if path.startswith('bin/') else 0o644
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *arguments):
        pass


class Installer(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        root = Path(self.scratch.name)
        self.site = root / 'site'
        self.home = root / 'home'
        self.home.mkdir()
        self.stubs = root / 'stubs'
        self.stubs.mkdir()
        self.uname('Darwin', 'arm64')
        handler = lambda *a, **k: Quiet(*a, directory=str(self.site), **k)  # noqa: E731
        self.server = ThreadingHTTPServer(('127.0.0.1', 0), handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = f'http://127.0.0.1:{self.server.server_address[1]}'

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.scratch.cleanup()

    def uname(self, system, machine):
        script = self.stubs / 'uname'
        script.write_text(f'#!/bin/sh\ncase "$1" in -s) echo {system};; -m) echo {machine};; esac\n')
        script.chmod(0o755)

    def publish(self, version, latest=True, tamper_archive=False, corrupt_sums=False, broken=False):
        # GitHub Releases serves each tag's assets under download/v<version>/.
        folder = self.site / 'releases' / f'v{version}'
        folder.mkdir(parents=True, exist_ok=True)
        data = release_archive(version, corrupt_sums, broken)
        archive = f'rava-{version}-{TARGET}.tar.gz'
        (folder / archive).write_bytes(data + (b'x' if tamper_archive else b''))
        (folder / (archive + '.sha256')).write_text(f'{hashlib.sha256(data).hexdigest()}  {archive}\n')
        if latest:
            (self.site / 'install').mkdir(exist_ok=True)
            (self.site / 'install' / 'latest').write_text(version + '\n')

    def run_installer(self, *arguments, path_has_bin=False):
        path = f'{self.stubs}:{os.environ["PATH"]}'
        if path_has_bin:
            path = f'{self.home}/.local/bin:{path}'
        environment = {**os.environ, 'PATH': path, 'HOME': str(self.home)}
        return subprocess.run(['sh', str(INSTALLER), '--base', self.base, '--releases', self.base + '/releases', *arguments],
                              capture_output=True, text=True, env=environment)

    def test_it_installs_the_latest_release_and_writes_the_commands(self):
        self.publish('1.2.3-rc-1')
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr)
        current = self.home / '.local/share/rava/current'
        self.assertEqual(current.resolve(), (self.home / f'.local/share/rava/versions/1.2.3-rc-1/rava-1.2.3-rc-1-{TARGET}').resolve())
        shown = subprocess.run([str(self.home / '.local/bin/rava')], capture_output=True, text=True)
        self.assertEqual(shown.stdout.strip(), 'rava 1.2.3-rc-1')
        self.assertTrue((self.home / '.local/bin/rava-lsp').is_file())
        self.assertIn('rava 1.2.3-rc-1', result.stdout)
        self.assertIn('export PATH=', result.stdout)
        self.assertNotIn('export PATH=', self.run_installer(path_has_bin=True).stdout)

    def test_the_command_starts_the_release_by_its_own_path_and_passes_its_arguments(self):
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        command = self.home / '.local/bin/rava'
        self.assertFalse(command.is_symlink())
        started = subprocess.run([str(command), 'where'], capture_output=True, text=True).stdout.strip()
        self.assertEqual(started, str(self.home / '.local/share/rava/current/bin/rava'))
        echoed = subprocess.run([str(command), 'run', 'a b.rava'], capture_output=True, text=True).stdout.strip()
        self.assertEqual(echoed, 'rava 1.0.0 run a b.rava')

    def test_an_older_linked_install_is_replaced_without_writing_into_the_release(self):
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        release = self.home / f'.local/share/rava/versions/1.0.0/rava-1.0.0-{TARGET}/bin/rava'
        original = release.read_bytes()
        command = self.home / '.local/bin/rava'
        command.unlink()
        command.symlink_to(self.home / '.local/share/rava/current/bin/rava')
        self.assertEqual(self.run_installer().returncode, 0)
        self.assertFalse(command.is_symlink())
        self.assertEqual(release.read_bytes(), original)
        self.assertEqual(sorted(p.name for p in (self.home / '.local/bin').iterdir()), ['rava', 'rava-lsp'])

    def test_a_home_folder_with_a_quote_and_a_space_still_works(self):
        self.home = Path(self.scratch.name) / "it's a home"
        self.home.mkdir()
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        shown = subprocess.run([str(self.home / '.local/bin/rava')], capture_output=True, text=True)
        self.assertEqual(shown.stdout.strip(), 'rava 1.0.0')

    def test_a_named_version_is_installed_instead_of_the_latest(self):
        self.publish('1.0.0')
        self.publish('2.0.0')
        self.assertEqual(self.run_installer('--version', '1.0.0').returncode, 0)
        self.assertIn('1.0.0', os.readlink(self.home / '.local/share/rava/current'))

    def test_running_it_again_is_safe_and_switches_to_the_newer_release(self):
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        self.assertEqual(self.run_installer().returncode, 0)
        self.publish('1.1.0')
        self.assertEqual(self.run_installer().returncode, 0)
        self.assertIn('1.1.0', os.readlink(self.home / '.local/share/rava/current'))
        self.assertTrue((self.home / '.local/share/rava/versions/1.0.0').is_dir())

    def test_a_download_that_does_not_match_its_checksum_installs_nothing(self):
        self.publish('1.0.0', tamper_archive=True)
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn('does not match', result.stderr)
        self.assertFalse((self.home / '.local/share/rava').exists())
        self.assertFalse((self.home / '.local/bin').exists() and any((self.home / '.local/bin').iterdir()))

    def test_a_release_whose_files_differ_from_its_sums_is_not_activated(self):
        self.publish('1.0.0', corrupt_sums=True)
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn('SHA256SUMS', result.stderr)
        self.assertFalse((self.home / '.local/share/rava/current').exists())

    def test_a_platform_without_a_qualified_release_is_refused_with_the_supported_list(self):
        self.publish('1.0.0')
        for system, machine in [('Linux', 'x86_64'), ('Linux', 'aarch64'), ('Darwin', 'x86_64')]:
            self.uname(system, machine)
            result = self.run_installer()
            self.assertEqual(result.returncode, 1, (system, machine))
            self.assertIn('no qualified release', result.stderr)
            self.assertIn('macOS on Apple silicon', result.stderr)
        self.assertFalse((self.home / '.local/share/rava').exists())

    def test_bad_versions_and_insecure_download_addresses_are_refused(self):
        self.publish('1.0.0')
        for bad in ['../x', 'a b', '1.0.0/../../x']:
            self.assertEqual(self.run_installer('--version', bad).returncode, 1, bad)
        environment = {**os.environ, 'PATH': f'{self.stubs}:{os.environ["PATH"]}', 'HOME': str(self.home)}
        for option in ['--base', '--releases']:
            result = subprocess.run(['sh', str(INSTALLER), option, 'http://example.org'], capture_output=True, text=True, env=environment)
            self.assertEqual(result.returncode, 1, option)
            self.assertIn('https://', result.stderr)
        unknown = subprocess.run(['sh', str(INSTALLER), '--bogus'], capture_output=True, text=True, env=environment)
        self.assertIn('unknown option', unknown.stderr)

    def test_a_release_whose_rava_does_not_start_is_not_activated(self):
        self.publish('1.0.0')
        self.assertEqual(self.run_installer().returncode, 0)
        self.publish('1.1.0', broken=True)
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn('does not start', result.stderr)
        self.assertIn('1.0.0', os.readlink(self.home / '.local/share/rava/current'))

    def test_an_unreachable_site_fails_without_installing(self):
        result = self.run_installer('--version', '9.9.9')
        self.assertEqual(result.returncode, 1)
        self.assertIn('cannot download', result.stderr)


if __name__ == '__main__':
    unittest.main()
