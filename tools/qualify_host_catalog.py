"""Build paired hosts and retain four pending native qualification packs."""
import argparse
import sys

from configuration_host.execution import linux_inner, run
from configuration_host.execution_io import cancellable, failure


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    choice=parser.add_mutually_exclusive_group(required=True)
    choice.add_argument('--plan')
    choice.add_argument('--linux-inner',help=argparse.SUPPRESS)
    args=parser.parse_args(argv)
    try:
        with cancellable():
            return linux_inner(args.linux_inner) if args.linux_inner else run(args.plan)
    except BaseException as error:
        if isinstance(error,SystemExit):raise
        record=failure(error)
        print(record['class']+': '+record['description'],file=sys.stderr)
        return 1


if __name__=='__main__':raise SystemExit(main())
