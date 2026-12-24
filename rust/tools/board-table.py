"""Makes src/boards.tsv: the names LibreHardwareMonitor gives the fan headers and temps of each board with an ITE Super I/O
chip, so "System Fan #4 / Pump" is the same header (and the same pump) in this program as in fan-curve.ps1.

  py -3 board-table.py <SuperIOHardware.cs> <Identification.cs> > ../src/boards.tsv      (LibreHardwareMonitor v0.9.6)

Rows: maker <tab> board name <tab> chip group <tab> T|F|C lists "index=name;..."; maker "*" and board "*" are the fallbacks.
"""
import re, sys

hw = open(sys.argv[1], encoding='utf-8-sig').read()
idn = open(sys.argv[2], encoding='utf-8-sig').read()
sys.stdout.reconfigure(encoding='utf-8', newline='\n')

names = {}
pend = []
for l in idn.splitlines():
    m = re.search(r'case var _ when name\.(Equals|StartsWith)\("([^"]+)"', l)
    if m:
        pend.append(m.group(2))
        continue
    m = re.search(r'return Model\.(\w+);', l)
    if m:
        names.setdefault(m.group(1), []).extend(pend)
    if 'return ' in l:
        pend = []


def body(fn):
    i = hw.index('private static void ' + fn)
    i = hw.index('{', hw.index(')', i))
    d, j = 0, i
    while True:
        d += {'{': 1, '}': -1}.get(hw[j], 0)
        j += 1
        if d == 0:
            return hw[i:j]


def block(s, i):
    """the {...} that starts at or after i: (inside, end)"""
    i = s.index('{', i)
    d, j = 0, i
    while True:
        d += {'{': 1, '}': -1}.get(s[j], 0)
        j += 1
        if d == 0:
            return s[i + 1:j - 1], j


def lists(code, model):
    """the Add calls that run for `model`, if (model == ...) branches settled"""
    o = {'T': [], 'F': [], 'C': []}
    while True:
        m = re.search(r'if \((model (?:==|is) [^)]*)\)', code)
        if not m:
            break
        yes, e = block(code, m.end())
        no = ''
        r = re.match(r'\s*else\s*\{', code[e:])
        if r:
            no, e2 = block(code, e)
            e = e2
        hit = model in re.findall(r'Model\.(\w+)', m.group(1))
        code = code[:m.start()] + (yes if hit else no) + code[e:]
    for kind, name, idx in re.findall(r'\w\.Add\(new (Temperature|Fan|Control)\("([^"]+)", (\d+)', code):
        o[kind[0]].append((int(idx), name))
    return o


def text(o):
    return '\t'.join(';'.join('%d=%s' % x for x in o[k]) for k in 'TFC')


print('# The header and temp names per board come from LibreHardwareMonitor v0.9.6 (SuperIOHardware.cs, Identification.cs),')
print('# Copyright (C) LibreHardwareMonitor and Contributors, Mozilla Public License 2.0 (http://mozilla.org/MPL/2.0/).')
print('# This file is under the MPL 2.0; the rest of the program is MIT. Made by tools/board-table.py, never by hand.')
n = 0
for g in 'ABC':
    b = body('GetIteConfigurations' + g)
    parts = re.split(r'\n {12}(?=case Manufacturer\.|default:)', b)
    makers = []
    for p in parts[1:]:
        m = re.match(r'case Manufacturer\.(\w+):', p)
        if m:
            makers.append(m.group(1))
        if 'break;' not in p and 'switch (model)' not in p:
            continue
        cases = re.split(r'\n {20}(?=case Model\.|default:)', p) if 'switch (model)' in p else []
        models = []
        for c in cases[1:]:
            m = re.match(r'case Model\.(\w+):', c)
            models.append(m.group(1) if m else '*')
            if not re.search(r'\.Add\(|break;|for \(', c):
                continue
            for mod in models:
                o = lists(c, mod)
                if not o['C']:
                    continue
                for mk in makers:
                    for nm in names.get(mod, []) if mod != '*' else ['*']:
                        print('\t'.join([mk, nm, g, text(o)]))
                        n += 1
            models = []
        if m or cases:
            makers = []
print('%d rows' % n, file=sys.stderr)
