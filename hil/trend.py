#!/usr/bin/env python3
"""trend.py [N]: the failures of the last N CI runs (default 10) on the
lab PC, by check, so a failure that comes back shows as one, whatever
the run it came with (docs/testing/hil-runner.md, "Results on the lab
PC").

Reads /var/lib/spork-hil/results/<run>-<commit>/<board>/**/summary.md
and prints, for each check that did not pass (FAIL, BOARD FAILURE, RIG
FAILURE), the boards, the number of runs and the runs it failed in, then
the runs without results for a board. Exit code 0.
"""
import collections
import glob
import os
import re
import sys

BASE = os.environ.get('SPORK_HIL_RESULTS', '/var/lib/spork-hil/results')
BAD = re.compile(r'\*\*FAIL\*\*|BOARD FAILURE|RIG FAILURE')


def run_number(d):
    m = re.match(r'(\d+)-', os.path.basename(d.rstrip('/')))
    return int(m.group(1)) if m else -1


def main(argv):
    n = int(argv[1]) if len(argv) > 1 else 10
    runs = sorted((d for d in glob.glob(f'{BASE}/*/') if run_number(d) >= 0), key=run_number)[-n:]
    if not runs:
        print(f'no results in {BASE}')
        return 0
    seen = collections.defaultdict(lambda: collections.defaultdict(set))
    missing = []
    for d in runs:
        run = os.path.basename(d.rstrip('/'))
        for board in ('rp2040', 'rp2350', 'wifi'):
            if not os.path.isdir(d + board):
                if board != 'wifi':
                    missing.append(f'{run} {board}')
                continue
            for f in glob.glob(f'{d}{board}/**/summary.md', recursive=True):
                text = open(f, errors='replace').read()
                if 'Result: FAIL' in text and not BAD.search(text.replace('**Result: FAIL', '')):
                    # A suite that stopped without a failing row (an
                    # exception, a killed step).
                    title = next((l[3:].strip() for l in text.splitlines() if l.startswith('## ')), f)
                    seen[(title, 'NO ROW')][board].add(run_number(d))
                for line in text.splitlines():
                    cells = [c.strip() for c in line.split('|')]
                    if len(cells) < 4 or not BAD.search(cells[2]):
                        continue
                    kind = 'FAIL' if 'FAIL**' in cells[2] and 'BOARD' not in cells[2] else cells[2].strip('*')
                    seen[(cells[1], kind)][board].add(run_number(d))
    print(f'Runs {run_number(runs[0])} to {run_number(runs[-1])} ({len(runs)} runs)')
    if not seen:
        print('no failures')
    for (check, kind), boards in sorted(seen.items(), key=lambda kv: -sum(len(r) for r in kv[1].values())):
        for board, rs in sorted(boards.items()):
            print(f'{len(rs):3} x {kind:13} {board:6} {check[:90]}  (runs {", ".join(map(str, sorted(rs)))})')
    for m in missing:
        print(f'no results: {m}')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv))
