"""Run the native adapter campaign against this qualification's publication (Design 111).

The witness tests compose a real adapter set with this Mac's tools, run its
conformance suite on both engines, admit it and use it from every ordinary
command, faults included. They need a host publication, so the incremental
gate skips them; this step runs them once the review step has published.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', required=True)
    parser.add_argument('--publication', required=True, help="the review step's publication directory")
    parser.add_argument('--target-directory', required=True)
    parser.add_argument('--output', required=True)
    args = parser.parse_args(argv)
    output = Path(args.output)
    output.mkdir(parents=True)
    publication = Path(args.publication).resolve()
    environment = dict(os.environ, RAVA_TEST_HOST_PUBLICATION=str(publication), PYTHON=sys.executable,
                       CARGO_TARGET_DIR=str(args.target_directory), CARGO_NET_OFFLINE='true')
    command = ['cargo', 'test', '--frozen', '-p', 'rava-cli', '--test', 'native_witness', '--',
               '--test-threads', '1', '--nocapture']
    started = time.monotonic()
    with (output / 'test.log').open('wb') as log:
        result = subprocess.run(command, cwd=args.workspace, env=environment, stdout=log,
                                stderr=subprocess.STDOUT)
    text = (output / 'test.log').read_text(errors='replace')
    # Both tests must run; the composition test skips without a publication.
    passed = (result.returncode == 0 and 'test result: ok. 2 passed' in text
              and 'skipped: needs RAVA_TEST_HOST_PUBLICATION' not in text)
    value = {'status': 'passed' if passed else 'failed', 'command': command, 'exit': result.returncode,
             'publication': str(publication), 'seconds': round(time.monotonic() - started, 1)}
    (output / 'result.json').write_text(json.dumps(value, indent=2) + '\n')
    print(json.dumps(value), flush=True)
    return 0 if passed else 1


if __name__ == '__main__':
    sys.exit(main())
