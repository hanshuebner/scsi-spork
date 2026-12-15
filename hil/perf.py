#!/usr/bin/env python3
"""perf.py PERF_JSON [BOARD]: the performance gate (TST-14).

Compares the smoke suite's measurements (PERF_JSON) with the limits of
the board (HIL_BOARD, or BOARD) in hil/perf-baseline.json: throughputs
in MB/s with their `floors`, access times in ms (metrics ending in `-ms`)
with their `ceilings`. Prints one line per metric; the last line sums
up. Exit code: 0 every metric within its limit, 1 one outside, 2 no
limits for the board or a metric missing.

    perf.py --record PERF_JSON... prints the worst of several runs per
                                  metric (the minimum throughput, the
                                  maximum access time), for new limits
"""
import json
import os
import sys

BASELINE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'perf-baseline.json')


def main(argv):
    if argv[:1] == ['--record']:
        runs = [json.load(open(p)) for p in argv[1:]]
        keys = sorted(set().union(*runs))
        worst = {k: (max if k.endswith('-ms') else min)(r[k] for r in runs if k in r) for k in keys}
        print(json.dumps({k: round(v, 2) for k, v in worst.items()}, indent=2))
        return 0
    got = json.load(open(argv[0]))
    board = argv[1] if len(argv) > 1 else os.environ.get('HIL_BOARD', 'rp2040')
    floors = json.load(open(BASELINE)).get(board)
    if not floors:
        print(f'no floors for board {board} in {BASELINE}')
        return 2
    low, missing = [], []
    limits = [(k, v, False) for k, v in floors.get('floors', {}).items()]
    limits += [(k, v, True) for k, v in floors.get('ceilings', {}).items()]
    for k, limit, ceiling in sorted(limits):
        unit, name = ('ms', 'ceiling') if ceiling else ('MB/s', 'floor')
        if k not in got:
            missing.append(k)
            print(f'{k}: not measured ({name} {limit})')
            continue
        v = got[k]
        bad = v > limit if ceiling else v < limit
        mark = ('ABOVE' if ceiling else 'BELOW') if bad else 'ok'
        print(f'{k}: {v:.2f} {unit}, {name} {limit:.2f} ({100 * (v / limit - 1):+.0f} %) {mark}')
        if bad:
            low.append(k)
    if missing:
        print(f'{len(missing)} metrics not measured: {", ".join(missing)}')
        return 2
    if low:
        print(f'{len(low)} outside their limits: {", ".join(low)}')
        return 1
    print(f'all {len(limits)} metrics within their limits')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
