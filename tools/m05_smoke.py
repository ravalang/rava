"""Routine native/reference checks for M05 runtime resources."""
from __future__ import annotations
import argparse
from pathlib import Path
from m05_acceptance import main as acceptance, file_hash
from native_smoke import cargo_artifacts

CASES = (
    'round_receipt_original', 'utf8_roundtrip_4',
    'duration_weeks_18446744073709551617', 'series_sort_1',
    'calendar_gap_reject', 'calendar_overlap_later', 'batch_until_2',
    'stream_success_end_close', 'stream_forward_consumption',
    'stream_double_close', 'stream_take_discards_owner', 'lifecycle_list_consumption',
    'cell_named_closure_update', 'cell_closure_cycle',
    'file_transform_durable', 'file_replace_matching', 'file_grant_absent',
    'compound_file_stream_close',
)

def main(arguments=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace',type=Path,default=Path(__file__).resolve().parent.parent)
    parser.add_argument('--compiler',type=Path);parser.add_argument('--runtime',type=Path)
    parser.add_argument('--report',type=Path,required=True)
    args=parser.parse_args(arguments)
    if bool(args.compiler)!=bool(args.runtime):parser.error('supply both compiler and runtime')
    compiler,runtime=(args.compiler,args.runtime) if args.compiler else cargo_artifacts(args.workspace)
    fixtures=Path(__file__).resolve().parent/'fixtures/m05'
    return acceptance(['--mode','both','--native-scheduled','--generated','0',
        '--case-list',','.join(CASES),'--compiler',str(compiler),'--runtime',str(runtime),
        '--compiler-sha256',file_hash(compiler),'--runtime-sha256',file_hash(runtime),
        '--contract',str(fixtures/'contract.json'),'--diagnostics',str(fixtures/'diagnostics.json'),
        '--timeout','90','--report',str(args.report)])
if __name__=='__main__':raise SystemExit(main())
