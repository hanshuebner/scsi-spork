#!/usr/bin/env python3
"""perf.py PERF_JSON [BOARD]: the performance gate (TST-14).

Compares the smoke suite's measurements (PERF_JSON, MB/s per metric)
with the floors of the board (HIL_BOARD, or BOARD) in
hil/perf-baseline.json. Prints one line per metric; the last line sums
up. Exit code: 0 every metric at or above its floor, 1 one below, 2 no
floors for the board or a metric missing.

    perf.py --record PERF_JSON... prints the minimum of several runs per
                                  metric, for new floors
"""
import json
import os
import sys

BASELINE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'perf-baseline.json')


def main(argv):
    if argv[:1] == ['--record']:
        runs = [json.load(open(p)) for p in argv[1:]]
        keys = sorted(set().union(*runs))
        print(json.dumps({k: round(min(r[k] for r in runs if k in r), 2) for k in keys}, indent=2))
        return 0
    got = json.load(open(argv[0]))
    board = argv[1] if len(argv) > 1 else os.environ.get('HIL_BOARD', 'rp2040')
    floors = json.load(open(BASELINE)).get(board)
    if not floors:
        print(f'no floors for board {board} in {BASELINE}')
        return 2
    low, missing = [], []
    for k, floor in sorted(floors['floors'].items()):
        if k not in got:
            missing.append(k)
            print(f'{k}: not measured (floor {floor})')
            continue
        v = got[k]
        mark = 'ok' if v >= floor else 'BELOW'
        print(f'{k}: {v:.2f} MB/s, floor {floor:.2f} ({100 * (v / floor - 1):+.0f} %) {mark}')
        if v < floor:
            low.append(k)
    if missing:
        print(f'{len(missing)} metrics not measured: {", ".join(missing)}')
        return 2
    if low:
        print(f'{len(low)} below their floors: {", ".join(low)}')
        return 1
    print(f'all {len(floors["floors"])} metrics at or above their floors')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
