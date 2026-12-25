"""Fault tests of the Rust control program on a simulated PC (FANCURVE_FAKE_HW: sensors in pc.json, one file per fan
control that outlives the program, as a chip's registers do). Every part is ended at a bad moment; the fans must be back
at the board's own setting or at 100% within seconds, the pump untouched, no process left. No hardware, no admin.

  py -3 tests/rust_faults.py --exe <fan-curve.exe> [--only <text>]      exit 0 = all pass
"""
import argparse, ctypes, ctypes.wintypes as W, json, os, re, shutil, subprocess, sys, tempfile, time, uuid

k32 = ctypes.WinDLL('kernel32', use_last_error=True)
k32.OpenProcess.restype = W.HANDLE
k32.CreateToolhelp32Snapshot.restype = W.HANDLE
psapi = ctypes.WinDLL('psapi')


class PE(ctypes.Structure):
    _fields_ = [('dwSize', W.DWORD), ('cntUsage', W.DWORD), ('pid', W.DWORD), ('heap', ctypes.c_void_p), ('mod', W.DWORD), ('threads', W.DWORD), ('ppid', W.DWORD), ('pri', ctypes.c_long), ('flags', W.DWORD), ('exe', ctypes.c_wchar * 260)]


class PMC(ctypes.Structure):
    _fields_ = [('cb', W.DWORD), ('faults', W.DWORD)] + [(n, ctypes.c_size_t) for n in ('peak_ws', 'ws', 'a', 'b', 'c', 'd', 'pagefile', 'peak_pagefile', 'private')]


def snapshot():
    h = W.HANDLE(k32.CreateToolhelp32Snapshot(2, 0))
    e = PE()
    e.dwSize = ctypes.sizeof(PE)
    v = []
    ok = k32.Process32FirstW(h, ctypes.byref(e))
    while ok:
        v.append((e.pid, e.ppid, e.exe, e.threads))
        ok = k32.Process32NextW(h, ctypes.byref(e))
    k32.CloseHandle(h)
    return v


def usage(pid):
    """(private bytes, working set, handles, threads, cpu seconds) of a process"""
    h = W.HANDLE(k32.OpenProcess(0x1000, False, pid))
    if not h:
        return None
    m, n = PMC(), W.DWORD()
    m.cb = ctypes.sizeof(PMC)
    psapi.GetProcessMemoryInfo(h, ctypes.byref(m), m.cb)
    k32.GetProcessHandleCount(h, ctypes.byref(n))
    t = [W.FILETIME() for _ in range(4)]
    k32.GetProcessTimes(h, *[ctypes.byref(x) for x in t])
    k32.CloseHandle(h)
    cpu = sum(x.dwHighDateTime * 2 ** 32 + x.dwLowDateTime for x in t[2:]) / 1e7
    return m.private, m.ws, n.value, next((p[3] for p in snapshot() if p[0] == pid), 0), cpu


# The processes of this test run, by handle. A number or a name alone never says whose a process is; while its handle is
# open Windows gives its number to no other one. Nothing outside OWN is ever ended or counted.
OWN = {}
FILETIME_1970 = 116444736000000000


def born(h):
    t = [W.FILETIME() for _ in range(4)]
    return t[0].dwHighDateTime << 32 | t[0].dwLowDateTime if k32.GetProcessTimes(W.HANDLE(h), *[ctypes.byref(x) for x in t]) else 0


def ftime(t):
    return int(t * 1e7) + FILETIME_1970


BEGAN = ftime(time.time())


def own(pid, parent=None, by=None, exe=None):
    """takes a process in: started by `parent` (ours), or named in a file one of ours wrote at `by`, or run from `exe` (a copy
    in a folder of this run). False when it is another one that has the number now"""
    if pid in OWN:
        return True
    h = k32.OpenProcess(0x101001, False, pid)
    if not h:
        return False
    b = born(h)
    good = b >= (born(OWN[parent]) if parent else BEGAN) and (by is None or b <= ftime(by) + 200000)
    if good and exe:
        s, n = ctypes.create_unicode_buffer(1024), W.DWORD(1024)
        good = k32.QueryFullProcessImageNameW(W.HANDLE(h), 0, s, ctypes.byref(n)) and os.path.normcase(s.value) == os.path.normcase(exe)
    if good:
        OWN[pid] = h
    else:
        k32.CloseHandle(W.HANDLE(h))
    return bool(good)


def running(pid):
    return pid in OWN and k32.WaitForSingleObject(W.HANDLE(OWN[pid]), 0) == 258


def kill(pid):
    return pid in OWN and k32.TerminateProcess(W.HANDLE(OWN[pid]), 9) != 0


def children(pid, exe):
    """the running programs one of ours started, also after its own end"""
    now = time.time()
    return [p[0] for p in snapshot() if p[1] == pid and p[2].lower() == os.path.basename(exe).lower() and own(p[0], pid, now) and running(p[0])] if pid in OWN else []


def noted(d, ext):
    """[(when, pid)] of the stand-in programs that left their number as a file name in `d`"""
    v = []
    for f in os.listdir(d):
        if f.endswith(ext):
            t = os.path.getmtime(os.path.join(d, f))
            own(int(f[:-len(ext)]), by=t)
            v.append((t, int(f[:-len(ext)])))
    return sorted(v)


PUMP = 'System Fan #4 / Pump'


class Pc:
    """a simulated PC with its own folder, config and lock"""

    def __init__(self, exe, cfg=None, env=None):
        self.exe = exe
        self.dir = tempfile.mkdtemp(prefix='fancurve-fault-')
        self.hw = os.path.join(self.dir, 'hw')
        os.mkdir(self.hw)
        self.pc = {'cpu': {'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 60.5}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}}, 'gpu': {'name': 'Fake GPU', 'temps': {'GPU Core': 50}, 'load': {'GPU Core': 10}},
                   'board': {'temps': {'System': 40}}, 'headers': [{'name': 'CPU Fan', 'rpm': 1000}, {'name': 'System Fan #1', 'rpm': 900}, {'name': PUMP, 'rpm': 3100}, {'name': 'System Fan #2', 'rpm': 0}]}
        self.set()
        self.cfg = os.path.join(self.dir, 'fan-curve.json')
        json.dump(dict({'backend': 'lhm', 'intervalSec': 1, 'ambientEnabled': False, 'perHeader': True, 'autoProfile': {'enabled': False}}, **(cfg or {})), open(self.cfg, 'w'))
        self.env = dict(os.environ, FANCURVE_FAKE_HW=self.hw, FANCURVE_TEST_MUTEX=uuid.uuid4().hex, FANCURVE_TEST_HANGMS='3000', FANCURVE_TEST_PAUSEMS='2000', FANCURVE_TEST_BATTERY='0')
        self.env.update(env or {})
        self.pids = set()

    def set(self, **k):
        self.pc.update(k)
        t = os.path.join(self.hw, 'pc.tmp')
        json.dump(self.pc, open(t, 'w'))
        for _ in range(500):
            try:
                os.replace(t, os.path.join(self.hw, 'pc.json'))
                return
            except PermissionError:
                time.sleep(0.02)
        raise RuntimeError('pc.json could not be written: the test proves nothing')

    def start(self, *a):
        self.p = subprocess.Popen([self.exe, '-Config', self.cfg] + list(a), env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, creationflags=0x08000000)
        own(self.p.pid)
        self.pids.add(self.p.pid)
        return self.p

    def run(self, *a):
        return subprocess.run([self.exe, '-Config', self.cfg] + list(a), env=self.env, capture_output=True, text=True, creationflags=0x08000000, timeout=60)

    def loop(self):
        """the control loop the watcher runs now"""
        c = children(self.p.pid, self.exe)
        self.pids.update(c)
        return c[0] if c else None

    def ctl(self):
        v = []
        for i in range(4):
            for _ in range(20):
                try:
                    v.append(open(os.path.join(self.hw, '%d.ctl' % i)).read())
                    break
                except (OSError, PermissionError):
                    time.sleep(0.01)
            else:
                v.append('?')
        return v

    def log(self):
        p = os.path.join(self.dir, 'fan-curve.log')
        return open(p, encoding='utf-8').read() if os.path.exists(p) else ''

    def until(self, f, sec):
        t0 = time.time()
        while time.time() - t0 < sec:
            if f():
                return time.time() - t0
            time.sleep(0.05)
        return None

    driven = lambda s: s.until(lambda: all(c.startswith('soft') for c in s.ctl()[:2]), 15)
    AUTO = ['auto 40', 'auto 41', 'auto 42', 'auto 43']

    def left(self):
        """[(pid,)] of this PC's programs that still run, with all they started"""
        for p in list(self.pids):
            self.pids.update(children(p, self.exe))
        return [(p,) for p in self.pids if running(p)]

    def end(self):
        for p in self.left():
            kill(p[0])
        for _ in range(20):
            try:
                shutil.rmtree(self.dir)
                return
            except OSError:
                time.sleep(0.1)


def rd(p):
    """a JSON file another program writes now"""
    try:
        return json.load(open(p, encoding='utf-8-sig'))
    except (OSError, ValueError):
        return {}


tests = []
bad = 0


def test(f):
    tests.append(f)
    return f


def ok(c, what):
    global bad
    print(('PASS ' if c else 'FAIL ') + what)
    if not c:
        bad += 1
    return c


def handed_back(pc, sec, what):
    t = pc.until(lambda: pc.ctl() == Pc.AUTO, sec)
    ok(t is not None, '%s: every header is back at the board within %d s (%s)' % (what, sec, '%.1f s' % t if t is not None else ' '.join(pc.ctl())))


@test
def stop_request(mk):
    pc = mk()
    pc.start()
    ok(pc.driven() is not None, 'stop: the loop drives both fans (%s)' % ' '.join(pc.ctl()))
    ok(pc.ctl()[2:] == Pc.AUTO[2:], 'stop: the pump and the empty header are never written')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 5, 'stop')
    ok(pc.until(lambda: not pc.left(), 5) is not None and pc.p.wait() == 0, 'stop: watcher and loop ended, exit 0')
    ok('exit: fan headers back to the board default (lhm, per header)' in pc.log() and not os.path.exists(os.path.join(pc.dir, 'fan-defaults.json')), 'stop: the log says so and no record is left')


def broken(mk, name, breaks, why):
    pc = mk()
    pc.start()
    pc.driven()
    a = pc.loop()
    breaks(pc, a)
    handed_back(pc, 7, name)
    pc.set(crash=False, hang=False, panic=False)
    ok(pc.until(lambda: pc.loop() not in (None, a), 12) is not None and pc.driven() is not None, '%s: the watcher started the loop again and it drives the fans' % name)
    ok(re.search(why, pc.log()) is not None, '%s: the log names it' % name)
    ok(pc.ctl()[2:] == Pc.AUTO[2:], name + ': the pump was never written')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None and pc.ctl() == Pc.AUTO, name + ': stopped afterwards, nothing left')


@test
def own_console(mk):
    """the scheduled task gives the program a console window of its own: it must be gone, the loop running, and still stoppable"""
    u32 = ctypes.WinDLL('user32')
    pc = mk()
    si = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=0)
    pc.p = subprocess.Popen([pc.exe, '-Config', pc.cfg], env=pc.env, startupinfo=si, creationflags=subprocess.CREATE_NEW_CONSOLE)
    own(pc.p.pid)
    pc.pids.add(pc.p.pid)
    ok(pc.driven() is not None, 'own console: the loop drives the fans')
    pc.loop()

    def windows():
        v = []

        def each(h, _):
            n, p = ctypes.create_unicode_buffer(64), W.DWORD()
            u32.GetClassNameW(W.HWND(h), n, 64)
            u32.GetWindowThreadProcessId(W.HWND(h), ctypes.byref(p))
            if n.value == 'ConsoleWindowClass':
                v.append(p.value)
            return True
        u32.EnumWindows(ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)(each), 0)
        return v
    ok(pc.until(lambda: pc.p.pid not in windows(), 3) is not None, 'own console: no console window is left')
    ok(running(pc.p.pid), 'own console: the watcher runs on without it')
    a = pc.loop()
    kill(a)
    ok(pc.until(lambda: 'watcher: started again in' in pc.log(), 6) is not None, 'own console: the watcher still logs and starts the loop again')
    ok(pc.driven() is not None, 'own console: driven again')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None, 'own console: Turn off ends it')


@test
def goes_first(mk):
    """the task scheduler starts its programs below normal, with slow disk access: the watcher and the loop put that right"""
    nt = ctypes.WinDLL('ntdll')
    k = ctypes.WinDLL('kernel32', use_last_error=True)
    k.GetCurrentProcess.restype = k.OpenProcess.restype = W.HANDLE
    me = W.HANDLE(k.GetCurrentProcess())

    def put(what, v):
        nt.NtSetInformationProcess(me, what, ctypes.byref(ctypes.c_ulong(v)), 4)

    def has(pid):
        h, v = W.HANDLE(k.OpenProcess(0x1000, False, pid)), []
        for what in (33, 39):
            x = ctypes.c_ulong()
            nt.NtQueryInformationProcess(h, what, ctypes.byref(x), 4, None)
            v.append(x.value)
        v.append(k.GetPriorityClass(h))
        k.CloseHandle(h)
        return v
    pc = mk()
    # a child takes these over
    put(33, 1), put(39, 2)
    try:
        slow = has(os.getpid())[:2]
        pc.p = subprocess.Popen([pc.exe, '-Config', pc.cfg], env=pc.env, creationflags=0x4000 | subprocess.CREATE_NO_WINDOW)
    finally:
        put(33, 2), put(39, 5)
    own(pc.p.pid)
    pc.pids.add(pc.p.pid)
    ok(slow == [1, 2], f'goes first: the test starts it slow {slow}')
    ok(pc.driven() is not None, 'goes first: the loop drives the fans')
    a = pc.loop()
    ok(has(pc.p.pid) == [2, 5, 0x8000], f'goes first: the watcher {has(pc.p.pid)}')
    ok(has(a) == [2, 5, 0x8000], f'goes first: the loop {has(a)}')


@test
def loop_killed(mk):
    broken(mk, 'loop killed', lambda pc, a: kill(a), 'watcher: the control loop ended with code 9')


@test
def loop_crash(mk):
    broken(mk, 'loop crashed', lambda pc, a: pc.set(crash=True), 'watcher: the control loop ended with code')


@test
def loop_hang(mk):
    broken(mk, 'loop hung in a driver call', lambda pc, a: pc.set(hang=True), 'gave no sign of life for 3 s and was ended')


@test
def loop_panic(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(panic=True)
    handed_back(pc, 12, 'defect in a poll')
    ok('error: internal' in pc.log(), 'defect in a poll: logged as an error, the loop goes on')


@test
def growing_pause(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(crash=True)
    t = pc.until(lambda: pc.log().count('watcher: started again in') >= 3, 25)
    s = [float(x) for x in re.findall(r'started again in ([\d.]+) s', pc.log())]
    ok(t is not None and s[:3] == [2, 4, 8], 'crash loop: the pause grows (%s s), never a tight loop' % s)
    ok(pc.ctl() == Pc.AUTO, 'crash loop: the fans stay with the board meanwhile')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 5) is not None, 'crash loop: Turn off ends the watcher during the pause')


@test
def watcher_killed(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    kill(pc.p.pid)
    handed_back(pc, 5, 'watcher killed')
    ok(pc.until(lambda: not pc.left(), 5) is not None, 'watcher killed: the loop ended too')


@test
def both_killed(mk):
    pc = mk()
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    time.sleep(0.5)
    ok(pc.ctl()[0].startswith('soft'), 'both killed: nobody is left to hand the fans back (%s)' % pc.ctl()[0])
    r = pc.run('-RestoreAuto')
    ok(r.returncode == 0 and pc.ctl() == Pc.AUTO, 'both killed: -RestoreAuto hands them back from the record (exit %d, %s)' % (r.returncode, ' '.join(pc.ctl())))
    # a header left at an old percent and no longer driven after the next start
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    c = json.load(open(pc.cfg))
    json.dump(dict(c, headers=[{'match': 'CPU Fan', 'role': 'ignore'}, {'match': 'System Fan #1', 'role': 'case'}]), open(pc.cfg, 'w'))
    pc.start()
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40' and pc.ctl()[1].startswith('soft'), 8) is not None, 'both killed: the next start first hands back a header it no longer drives (%s)' % ' '.join(pc.ctl()))
    json.dump(c, open(pc.cfg, 'w'))
    pc.driven()
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    pc.until(lambda: not pc.left(), 6)
    # the next start must not take the leftover percent for the board's own setting
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    pc.start()
    time.sleep(3)
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 6, 'both killed, then a normal run')


@test
def sensor_loss(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': None}})
    t = pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 6)
    ok(t is not None, 'sensor loss: both fans at 100%% within %.1f s' % (t or 0))
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})
    time.sleep(3)
    ok(pc.ctl()[:2] == ['soft 100', 'soft 100'] and pc.ctl()[2] == 'auto 42', 'sensor loss: no temp at all: still 100%, the pump untouched')


@test
def ceiling(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 10) is not None, 'hard ceiling: 95 C runs both fans at 100%')


@test
def write_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 80}})
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40', 10) is not None and pc.ctl()[1].startswith('soft') and pc.ctl()[2:] == Pc.AUTO[2:], 'failed writes: that header is back at the board, the other one is driven (%s)' % ' '.join(pc.ctl()))
    ok('headers: CPU Fan: 3 errors in a row' in pc.log(), 'failed writes: the log names it')


@test
def default_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(failDefault=['CPU Fan'])
    time.sleep(1.5)
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: pc.ctl()[0] == 'soft 100' and pc.ctl()[1] == 'auto 41', 6) is not None, 'the board does not take a header back: it runs at 100%% (%s)' % ' '.join(pc.ctl()))
    ok('partly back to the board default' in pc.log(), 'the log says partly, never done')


@test
def pump_fixed(mk):
    pc = mk({'headers': [{'match': PUMP, 'role': 'pump', 'pumpFixedPct': 80}, {'match': 'CPU Fan', 'role': 'radiator'}, {'match': 'System Fan #1', 'role': 'case'}]})
    pc.start()
    pc.driven()
    ok(pc.until(lambda: pc.ctl()[2] == 'soft 80', 5) is not None, 'pumpFixedPct: the opted-in pump is held at 80%')
    kill(pc.loop())
    handed_back(pc, 6, 'pumpFixedPct, loop killed')


@test
def lost_control(mk):
    pc = mk({'verifyEveryLoops': 2})
    pc.start()
    pc.driven()
    open(os.path.join(pc.hw, '0.ctl'), 'w').write('auto 40')
    ok(pc.until(lambda: pc.ctl()[0].startswith('soft'), 6) is not None, 'another tool or a sleep took the header: written again within the check')


@test
def shadow(mk):
    pc = mk()
    # what a running program holds: the shadow must not change one byte of it
    pc.start()
    pc.driven()
    pc.loop()
    names = ('fan-learn.json', 'fan-control.json', 'hardware.json', 'fan-curve.json')
    was = {n: open(os.path.join(pc.dir, n)).read() for n in names if os.path.exists(os.path.join(pc.dir, n))}
    s = subprocess.Popen([pc.exe, '-Config', pc.cfg, '-Shadow'], env=dict(pc.env, FANCURVE_FAKE_HW=pc.hw), stdout=subprocess.DEVNULL, creationflags=0x08000000)
    own(s.pid)
    pc.pids.add(s.pid)
    sd = os.path.join(pc.dir, 'shadow')
    ok(pc.until(lambda: os.path.exists(os.path.join(sd, 'fan-status.json')), 8) is not None, 'shadow: runs beside the live loop and writes its own files')
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 5, 'live loop stopped')
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    time.sleep(4)
    lg = open(os.path.join(sd, 'fan-curve.log'), encoding='utf-8').read()
    ok(pc.ctl() == Pc.AUTO and 'dry-run: would set CPU Fan 100%' in lg, 'shadow: decides 100% at 95 C and writes no fan')
    ok(all(open(os.path.join(pc.dir, n)).read() == t for n, t in was.items()), 'shadow: the live files are unchanged')
    open(os.path.join(sd, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: s.poll() is not None, 5) is not None and pc.ctl() == Pc.AUTO, 'shadow: its own stop file ends it')


RAZER = r'''param([Parameter(ValueFromRemainingArguments = $true)]$a)
$d = Split-Path -Parent $MyInvocation.MyCommand.Path; $l = $a -join ' '
[IO.File]::AppendAllText("$d\calls.txt", "$l`n")
if (Test-Path "$d\hang") { [IO.File]::WriteAllText("$d\$PID.pid", ''); Start-Sleep 600 }
$r = if (Test-Path "$d\rpm") { [int][IO.File]::ReadAllText("$d\rpm") } else { 0 }
if ($l -match 'fan rpm (\d+)') { [IO.File]::WriteAllText("$d\rpm", $Matches[1]) }
if ($l -match 'fan auto') { Remove-Item "$d\rpm" -ErrorAction SilentlyContinue }
if ($l -match ' cmd ' -and (Test-Path "$d\noread")) { exit 3 }
if ($l -match '0x0d82') { "Response Packet { status: 2, args: [0, 1, 0, $([int]($r -gt 0))] }" }
if ($l -match '0x0d81') { "Response Packet { status: 2, args: [0, 1, $($r / 100)] }" }
'''


@test
def razer(mk):
    pc = mk({'backend': 'razer', 'perHeader': False, 'hysteresisC': 3, 'rampDownEverySec': 2, 'curve': [[50, 2600], [60, 3000], [68, 3500], [86, 5000]]}, {'FANCURVE_TEST_RAZERMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    c = json.load(open(pc.cfg))
    json.dump(dict(c, razerCli=cli), open(pc.cfg, 'w'))
    calls = lambda: open(os.path.join(pc.dir, 'calls.txt')).read() if os.path.exists(os.path.join(pc.dir, 'calls.txt')) else ''
    pc.start()
    # the stand-in razer-cli is a PowerShell script: slow to start on a busy PC
    ok(pc.until(lambda: 'fan rpm' in calls() and os.path.exists(os.path.join(pc.dir, 'rpm')), 40) is not None, 'razer: the loop sets an rpm')
    # the window reads this: a steady fan writes no line in the log, so the file must follow the sensors by itself
    now = lambda: (rd(os.path.join(pc.dir, 'fan-auto.json')) or {}).get('now') or {}
    cpu = lambda t: pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': t}})
    polls = lambda: [x for x in pc.log().splitlines() if x[20:].startswith('cpu=')]
    pc.until(lambda: now().get('cpu') == 60.5 and now().get('rpm') == 3000 and now().get('why') == '', 40)
    was = len(polls())
    cpu(60.8)
    ok(was > 0 and pc.until(lambda: now().get('cpu') == 60.8 and now().get('rpm') == 3000, 15) is not None and len(polls()) == was, 'razer: fan-auto.json has the reading of now, with no new line in the log')
    # cools one step under the curve point and comes back to it: the log's last line still says why the fan was over the curve
    cpu(64)
    pc.until(lambda: (now().get('rpm') or 0) > 3000 and now().get('avg') == 64, 20)
    cpu(57.5)
    ok(pc.until(lambda: 'hysteresis' in (now().get('why') or '') and now().get('rpm') == 3000, 30) is not None and 'why="hysteresis' in polls()[-1], 'razer: fan-auto.json says why the fan is over the curve')
    cpu(60)
    ok(pc.until(lambda: now().get('cpu') == 60 and now().get('avg') == 60 and now().get('why') == '', 20) is not None and 'why="hysteresis' in polls()[-1], 'razer: back on the curve, no reason any more, though the log still ends with one')
    kill(pc.loop())
    ok(pc.until(lambda: 'auto fan auto' in calls() and not os.path.exists(os.path.join(pc.dir, 'rpm')), 12) is not None, 'razer, loop killed: the watcher puts the fan back in auto')
    ok(pc.ctl() == Pc.AUTO, 'razer: no board header is written on a laptop')
    pc.until(lambda: 'fan rpm' in calls().split('auto fan auto')[-1], 20)
    open(os.path.join(pc.dir, 'hang'), 'w').close()
    pid = pc.until(lambda: noted(pc.dir, '.pid'), 25)
    ok(pid is not None and pc.until(lambda: not [p for _, p in noted(pc.dir, '.pid') if running(p)], 8) is not None, 'razer-cli hangs: ended at its limit, nothing of it left')
    ok(pc.until(lambda: 'did not answer in 3 s and was ended; next try in 5 s' in pc.log(), 5) is not None, 'razer-cli hangs: a pause before the next try')
    os.remove(os.path.join(pc.dir, 'hang'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not os.path.exists(os.path.join(pc.dir, 'rpm')), 'razer: stopped, the fan in auto, nothing left')


@test
def no_tach(mk):
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.set(headers=[dict(h, rpm=0) for h in pc.pc['headers']])
    pc.start()
    f = lambda: rd(os.path.join(pc.dir, 'fan-auto.json')).get('now') or {}
    ok(pc.until(lambda: f().get('cpu') == 60.5, 20) is not None and 'fan=-' in pc.log() and f().get('rpm') is None, 'no fan gives a speed: fan-auto.json has none, not the one that was set')


# ---- an unread sensor, a hung helper: never a slower fan ----
class Sim:
    """one run on the simulated clock; the speed of every fan at every poll"""

    def __init__(self, exe, rows, kind='lap', cfg=None, control=None, files=None, edits=None, load=None, rpm=None):
        self.dir = tempfile.mkdtemp(prefix='fancurve-sim-')
        c = {'ambientEnabled': False, 'autoProfile': {'enabled': False}, 'mode': 'target' if kind == 'tgt' else 'curve',
             'headers': [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu', 'gpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['gpu', 'board']}]}
        json.dump(dict(c, **(cfg or {})), open(os.path.join(self.dir, 'fan-curve.json'), 'w'))
        for n, v in (files or {}).items():
            json.dump(v, open(os.path.join(self.dir, n), 'w'))
        fx = {'load': load or [], 'control': control or [{'poll': 0, 'json': {'learning': False}}]}
        a = [exe, '-Config', os.path.join(self.dir, 'fan-curve.json')]
        if kind == 'pc':
            fx.update(headers=[{'name': 'System Fan #1', 'rpm': rpm or [1310]}, {'name': 'CPU Optional Fan', 'rpm': [1400]}], temps=[{'cpu': r[0], 'gpu': r[1], 'board': 40} for r in rows], edits=edits or [])
            a += ['-SimHeaders']
        else:
            t = lambda v: '-' if v is None else str(v)
            a += ['-SimTemps', ','.join(t(r[0]) + ':' + t(r[1]) for r in rows), '-SimLoad']
        p = os.path.join(self.dir, 'fx.json')
        json.dump(fx, open(p, 'w'))
        self.out = subprocess.run(a + [p], env=dict(os.environ, FANCURVE_TEST_BATTERY='0', FANCURVE_SIM_START='2026-01-05T08:00:00', FANCURVE_NO_HW='1'), capture_output=True, text=True, creationflags=0x08000000, timeout=60).stdout
        rd = lambda n: json.load(open(os.path.join(self.dir, n), encoding='utf-8-sig')) if os.path.exists(os.path.join(self.dir, n)) else {}
        self.auto, self.learn = rd('fan-auto.json'), rd('fan-learn.json')
        shutil.rmtree(self.dir, ignore_errors=True)
        n = len(rows)
        if kind != 'pc':
            self.s = {'fan': [int(x or y) for x, y in re.findall(r' cpu=\S* gpu=\S* (?:avg=\S+ )?(?:-> (\d+) rpm|target=(\d+) )', self.out)]}
        else:
            self.s = {'CPU Optional Fan': [0] * n, 'System Fan #1': [0] * n}
            for h, m, sec, f, p in re.findall(r'(?m)^\S+ (\d\d):(\d\d):(\d\d) mock: set (CPU Optional Fan|System Fan #1) (\d+)%', self.out):
                k = (int(h) * 3600 + int(m) * 60 + int(sec) - 28800) // 3
                self.s[f][k:] = [int(p)] * (n - k)
        self.good = all(len(v) == n for v in self.s.values())
        # the polls the ceiling came on and went off
        self.polls = [i for i, on in enumerate(x) if on] if (x := [' ceiling="' in l for l in self.out.splitlines() if re.match(r'\S+ \S+ cpu=', l)]) else []


GONE = None
LOST = r'%s not read since \d\d:\d\d:\d\d, its last value %s still counts; turning fan control off and on ends it'


@test
def unread_never_slower(mk):
    """the same temps with and without lost readings: at no poll and on no fan slower"""
    n, at = 24, 8
    lost = {'once': lambda i: i == at, 'gone': lambda i: i >= at, 'on and off': lambda i: i >= at and (i - at) % 4 < 3, 'back': lambda i: at <= i < 18}
    seen, slow = 0, []
    for kind in ('lap', 'tgt', 'pc'):
        for c, g in ((60, 84), (84, 60), (60, 92), (92, 60), (78, 50)):
            whole = Sim(mk.exe, [(c, g)] * n, kind)
            for ln, f in lost.items():
                for who in ('cpu', 'gpu', 'both'):
                    s = Sim(mk.exe, [(GONE if f(i) and who != 'gpu' else c, GONE if f(i) and who != 'cpu' else g) for i in range(n)], kind)
                    for k in s.s:
                        seen += 1
                        w = [i for i in range(n) if s.good and whole.good and s.s[k][i] < whole.s[k][i]]
                        if w or not (s.good and whole.good):
                            slow.append('%s CPU %d GPU %d, %s %s, %s: poll %s, %s for %s' % (kind, c, g, who, ln, k, w, s.s[k], whole.s[k]))
    ok(seen == 240 and not slow, 'readings lost once, for good, on and off, and back: %d runs of a fan, %d slower than with every reading%s' % (seen, len(slow), ''.join('\n     ' + x for x in slow[:4])))
    # a trim and a floor learned at a load, the steps back, a target changed and a profile switched after the loss
    fans, slow, seen = ('fan', 'CPU Optional Fan', 'System Fan #1'), [], 0
    pr = lambda t: {'Balanced': {'cpuTargetC': t, 'gpuTargetC': t + 3, 'learnDownPct': 20}, 'Quiet': {'cpuTargetC': 78, 'gpuTargetC': 78, 'learnDownPct': 20}}
    for kind in ('lap', 'pc'):
        for trim in (-15, 0, 8):
            for c, g in ((80, 45), (45, 81), (76, 77), (72, 79), (68, 60), (60, 72)):
                for who in ('cpu', 'gpu'):
                    for what in ('', 'target up', 'target down', 'switch'):
                        if kind == 'lap' and what.startswith('target'):
                            continue
                        ln = {'version': 1, 'resetAt': '', 'trims': {p: {f: trim for f in fans} for p in pr(0)}, 'floors': {}, 'sens': {}, 'tau': {f: 60 for f in fans}, 'targets': {p: {f: {'cpu': t['cpuTargetC'], 'gpu': t['gpuTargetC']} for f in fans} for p, t in pr(75).items()}}
                        hd = [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu', 'gpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['gpu', 'cpu']}]
                        t2 = {'target up': 80, 'target down': 69}.get(what)
                        run = lambda gone: Sim(mk.exe, [(GONE if gone and who == 'cpu' and i >= 8 else c, GONE if gone and who == 'gpu' and i >= 8 else g) for i in range(80)], kind, cfg={'profiles': pr(75), 'headers': hd}, files={'fan-learn.json': ln},
                                               control=[{'poll': 0, 'json': {'learning': True}}] + ([{'poll': 20, 'json': {'pin': 'Quiet'}}, {'poll': 50, 'json': {'pin': None}}] if what == 'switch' else []), edits=[{'poll': 20, 'profiles': pr(t2), 'headers': hd}] if t2 else None)
                        a, b = run(False), run(True)
                        for f in a.s:
                            seen += 1
                            w = [i for i in range(80) if b.s[f][i] < a.s[f][i]] if a.good and b.good else ['?']
                            if w:
                                slow.append('%s trim %d CPU %d GPU %d, %s lost, %s, %s: polls %s, %s for %s' % (kind, trim, c, g, who, what, f, w, b.s[f][::4], a.s[f][::4]))
    ok(seen == 360 and not slow, 'the same with the learner on, from a learned trim, target and profile changed after the loss: %d runs of a fan, %d slower%s' % (seen, len(slow), ''.join('\n     ' + x for x in slow[:4])))
    # the learner still steps back on the temp that reads
    ln = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {f: -15 for f in fans}}, 'floors': {}, 'sens': {}, 'tau': {}, 'targets': {}}
    for kind, f in (('lap', 'fan'), ('pc', 'CPU Optional Fan')):
        s = Sim(mk.exe, [(80, 45 if i < 4 else GONE) for i in range(60)], kind, cfg={'profiles': pr(75)}, files={'fan-learn.json': ln}, control=[{'poll': 0, 'json': {'learning': True}}])
        ok(s.good and s.learn['trims']['Balanced'][f] >= 0 and s.s[f][-1] > s.s[f][5], 'trim -15, target 75, GPU 45 C then lost, CPU 80 C (%s): the trim goes back to %s, the fan from %s to %s' % (kind, s.learn['trims']['Balanced'][f], s.s[f][5], s.s[f][-1]))
        ok([re.fullmatch(LOST % ('GPU temp', r'45\.0 C'), r['text']) is not None for r in s.auto['lost']] == [True], '    named in the status: %s' % s.auto['lost'][0]['text'])
        ok(s.auto['lost'][0]['text'] in next(r['note'] for r in s.auto['fans'] if r['name'] == f), '    and in the note of the fan')
    # the GPU load is a reading too: a profile it picked stays, and a fan taken for stalled stays at its max with no rpm
    lap = {'mode': 'curve', 'autoProfile': {'enabled': True, 'everySec': 3, 'loadSec': 6, 'holdSec': 9, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80}]}}
    ld = lambda gone: [{'processes': [], 'gpuLoad': GONE if gone and i >= 20 else 95} for i in range(50)]
    a, b = (Sim(mk.exe, [(60, 60)] * 50, 'lap', cfg=lap, load=ld(g)) for g in (False, True))
    ok(a.s == b.s and b.auto['profile'] == 'Game' and 'GPU load not read since' in b.auto['lost'][0]['text'], 'the GPU load is not read any more: the profile it picked stays (%s)' % b.auto['profileWhy'])
    s = Sim(mk.exe, [(55, 50)] * 40, 'pc', rpm=[1300] * 10 + [0] * 5 + [GONE] * 25)
    ok(s.good and min(s.s['System Fan #1'][12:]) == max(s.s['System Fan #1']) > s.s['System Fan #1'][5], 'a stalled fan whose rpm is not read any more stays at its max (%s)' % s.s['System Fan #1'][::5])
    for kind in ('lap', 'pc'):
        b, s = (Sim(mk.exe, [(55, GONE if gone and i >= 8 else 72) for i in range(90)], kind, control=[{'poll': 0, 'json': {'learning': True}}]) for gone in (False, True))
        ok(all(min(s.s[k][8:]) >= min(b.s[k][7], min(b.s[k][8:])) for k in s.s) and s.good, 'the learner takes nothing off for a cool CPU while the GPU at 72 C is not read (%s)' % kind)


@test
def ceiling_holds(mk):
    """rows, the first poll at full speed, the poll that lets go (None: to the end)"""
    k = [(60, 50)] * 4
    for what, rows, fire, rel in (
            ('GPU 92 C, then never read again', k + [(60, 92)] * 2 + [(60, GONE)] * 8, 5, None),
            ('GPU 92 C, not read, 84 C, not read, 81 C', k + [(60, 92)] * 2 + [(60, GONE)] * 5 + [(60, 84)] + [(60, GONE)] * 3 + [(60, 81)] * 2, 5, 15),
            ('the CPU fired it, the GPU read 92 C once, then nothing', k + [(90, 50), (90, 92)] + [(60, GONE)] * 6, 5, None),
            ('CPU 90 C, not read, 60 C', k + [(90, 50)] * 2 + [(GONE, 50)] * 5 + [(60, 50)] * 2, 5, 11),
            ('no temp at all, then only a cool CPU', k + [(60, 92)] * 2 + [(GONE, GONE)] * 3 + [(60, GONE)] * 6, 5, None),
            ('the CPU fired it, a GPU of 84 C is lost, the CPU cools down', k + [(86, 84)] * 2 + [(50, GONE)] * 6, 5, 7),
            ('one spike of 92 C with every reading there', k + [(60, 92)] + [(60, 50)] * 5, None, None)):
        for kind in ('lap', 'pc'):
            s = Sim(mk.exe, rows, kind)
            f = list(range(fire, rel if rel is not None else len(rows))) if fire is not None else []
            # the per-header line tells the ceiling per fan: judged by the speeds
            full = {'fan': 5000}.get('fan') if kind == 'lap' else 100
            ok(s.good and all(v[i] == full for v in s.s.values() for i in f) and ('ceiling: released' in s.out) == (rel is not None and fire is not None) and s.auto['ceiling']['active'] == (fire is not None and rel is None),
               'ceiling (%s): %s: %s' % (kind, what, 'never on' if fire is None else 'held to the end' if rel is None else 'let go at poll %d only' % rel))
            if fire and rel is None:
                ok(re.fullmatch(r'no GPU temp since \d\d:\d\d:\d\d, last read 92\.0 C \(limit 87 C\): held until it reads under 82 C', s.auto['ceiling']['why']) is not None and s.out.count('ceiling: still on, ') >= 1, '    status and log say why: %s' % s.auto['ceiling']['why'])


@test
def walk_stays_with_its_profile(mk):
    """the target of Balanced goes up at poll 10; Quiet runs from poll 25; Balanced again from poll 60"""
    prof = lambda t: {'Balanced': {'cpuTargetC': t, 'learnDownPct': 30}, 'Quiet': {'cpuTargetC': 80, 'learnDownPct': 30}}
    fans = ('CPU Optional Fan', 'System Fan #1')
    learned = {'version': 1, 'resetAt': '', 'trims': {p: {f: -5 for f in fans} for p in prof(0)}, 'floors': {p: {f: -5 for f in fans} for p in prof(0)}, 'sens': {}, 'tau': {},
               'targets': {p: {'CPU Optional Fan': {'cpu': t['cpuTargetC']}} for p, t in prof(70).items()}}
    hd = [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu'], 'curve': [[40, 50], [60, 80], [80, 100]]}]
    run = lambda up, sw: Sim(mk.exe, [(68, 40)] * 90, 'pc', cfg={'profiles': prof(70), 'headers': hd}, files={'fan-learn.json': learned}, edits=[{'poll': 10, 'profiles': prof(80), 'headers': hd}] if up else [],
                             control=[{'poll': 0, 'json': {'learning': True}}] + ([{'poll': 25, 'json': {'pin': 'Quiet'}}, {'poll': 60, 'json': {'pin': None}}] if sw else []))
    walks = lambda s: [(x[0], x[1]) for x in re.findall(r'(\d\d:\d\d:\d\d) learn: CPU Optional Fan \((\w+)\): [\d.]+ C under the raised target', s.out)]
    a, b, c = run(True, False), run(True, True), run(False, True)
    ok(len(walks(a)) >= 4, 'a raised target: the fast walk down runs while its profile does (%d steps)' % len(walks(a)))
    ok(0 < len(walks(b)) < 3 and all(p == 'Balanced' and t < '08:01:16' for t, p in walks(b)), 'a profile switch stops it for good (steps: %s)' % walks(b))
    q = lambda s: (s.learn['trims']['Quiet']['CPU Optional Fan'], s.learn['floors']['Quiet']['CPU Optional Fan'])
    ok(q(b) == q(c) == (-5, -5) and b.s['CPU Optional Fan'][26:59] == c.s['CPU Optional Fan'][26:59], 'the other profile, its target unchanged, keeps its floor and its speed (trim, floor %s)' % (q(b),))


@test
def razer_safety(mk):
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 3}, {'FANCURVE_TEST_RAZERMS': '3000', 'FANCURVE_TEST_SAFETYMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    has = lambda n: os.path.exists(os.path.join(pc.dir, n))
    rpm = lambda: open(os.path.join(pc.dir, 'rpm')).read() if has('rpm') else ''
    hung = lambda: noted(pc.dir, '.pid')
    pc.start()
    ok(pc.until(rpm, 40) is not None and int(rpm()) < 5000, 'razer: a normal speed first (%s)' % rpm())
    open(os.path.join(pc.dir, 'hang'), 'w').close()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    most = [0]

    def one():
        most[0] = max(most[0], sum(running(p) for _, p in hung()))
        return len(hung()) >= 7
    pc.until(one, 80)
    t = [x[0] for x in hung()]
    gap = max([b - a for a, b in zip(t[1:], t[2:])] or [99])
    ok(len(t) >= 7 and gap < 8 and most[0] <= 1, 'razer-cli hangs at 95 C: the write for the ceiling is tried at every poll (%d tries, longest gap %.1f s), at most %d at once' % (len(t), gap, most[0]))
    ok('a faster fan does not wait: tried again at the next poll' in pc.log(), 'razer-cli hangs at 95 C: the log says it goes on trying')
    os.remove(os.path.join(pc.dir, 'hang'))
    s = pc.until(lambda: rpm() == '5000', 20)
    ok(s is not None and s < 12, 'razer-cli answers again: 5000 rpm at the next poll (%.1f s), not after the pause' % (s or 99))
    # the state of the fan cannot be read: the ceiling is written all the same
    open(os.path.join(pc.dir, 'noread'), 'w').close()
    open(os.path.join(pc.dir, 'rpm'), 'w').write('3000')
    s = pc.until(lambda: rpm() == '5000', 20)
    time.sleep(4)
    ok(s is not None and rpm() == '5000', 'the fan state cannot be read at 95 C: 5000 rpm is written and stays, never the fallback of 4000')
    os.remove(os.path.join(pc.dir, 'noread'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not has('rpm'), 'razer: stopped, the fan in auto, nothing left')


@test
def razer_state_unread(mk):
    """every poll checks the state of the fan and cannot read it: a rising curve is written all the same, at once"""
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 1}, {'FANCURVE_TEST_HANGMS': '15000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    p = os.path.join(pc.dir, 'rpm')
    rpm = lambda: int((open(p).read() if os.path.exists(p) else '') or 0)
    pc.start()
    pc.until(lambda: 0 < rpm() < 4000, 40)
    open(os.path.join(pc.dir, 'noread'), 'w').close()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 79}})
    ok(pc.until(lambda: rpm() >= 4000, 30) is not None and not re.search(r'(?m)^\S+ \S+ (fallback|ceiling)', pc.log()), 'razer, the state cannot be read, 79 C: the higher speed goes out at once (%d rpm), not as a fallback after 3 errors' % rpm())
    os.remove(os.path.join(pc.dir, 'noread'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not os.path.exists(p), 'razer, state unread: stopped, the fan in auto')


NV = r"""Add-Type -OutputAssembly '%s' -OutputType ConsoleApplication -TypeDefinition 'using System; using System.IO; class P { static int Main() { string d = AppDomain.CurrentDomain.BaseDirectory, m = File.ReadAllText(Path.Combine(d, "nv.txt")).Trim();
if (m == "hang") { File.WriteAllText(Path.Combine(d, System.Diagnostics.Process.GetCurrentProcess().Id + ".nv"), ""); System.Threading.Thread.Sleep(600000); } if (m == "fail") { Console.WriteLine("NVIDIA-SMI has failed"); return 9; } Console.WriteLine(m == "junk" ? "[N/A]" : m); return 0; } }'"""


@test
def unread_gpu_holds(mk):
    pc = mk(env={'FANCURVE_TEST_NVMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})

    def nv(m):
        for _ in range(50):
            try:
                open(os.path.join(pc.hw, 'nv.txt'), 'w').write(m)
                return
            except OSError:
                time.sleep(0.05)
    why = lambda: (rd(os.path.join(pc.dir, 'fan-auto.json')).get('ceiling') or {}).get('why', '')
    full = lambda: pc.ctl()[:2] == ['soft 100', 'soft 100']
    nv('50')
    pc.start()
    pc.driven()
    ok(not full(), 'nvidia-smi reads 50 C: a normal speed')
    for m in ('fail', 'junk', 'hang'):
        nv('92')
        ok(pc.until(lambda: full() and re.search('at or over', why()), 40) is not None, 'nvidia-smi reads 92 C: both fans at 100%')
        nv(m)
        low = []
        t = pc.until(lambda: low.append(pc.ctl()) if not full() else why().startswith('no GPU temp since'), 40)
        low += [] if pc.until(lambda: not full(), 6) is None else [pc.ctl()]
        ok(t is not None and not low and 'last read 92.0 C (limit 87 C): held until it reads under 82 C' in why(), 'nvidia-smi, %s: 100%% holds, the status says why: %s' % ({'fail': 'exit code 9', 'junk': 'no number', 'hang': 'no answer'}[m], why()))
    ok(pc.log().count('ceiling: still on, no GPU temp since') == 3 and pc.log().count('nvidia-smi failed with exit code 9') == 1 and 'nvidia-smi did not answer in 3 s' in pc.log(), 'the log says it once each time, and what nvidia-smi did')
    # the loop itself breaks now: the new one goes on with the ceiling, not with "a GPU that never read"
    a = pc.loop()
    n = pc.log().count('ceiling: still on after the restart')
    kill(a)
    ok(pc.until(lambda: pc.log().count('ceiling: still on after the restart') > n and full(), 15) is not None, 'the loop is ended meanwhile: the next one starts at 100% and says why')
    ok(pc.until(lambda: not full(), 5) is None, 'and holds it while the GPU is not read')
    # the same for the restart Save makes
    stop = lambda w: (open(os.path.join(pc.dir, 's.tmp'), 'w').write(w), os.replace(os.path.join(pc.dir, 's.tmp'), os.path.join(pc.dir, 'fan-curve.stop')))
    time.sleep(2)
    stop('restart')
    pc.until(lambda: not pc.left(), 6)
    pc.start()
    ok(pc.until(full, 20) is not None and pc.until(lambda: not full(), 5) is None and why().startswith('no GPU temp since'), 'the whole task is restarted by Save: still 100%% (%s)' % why())
    lost = lambda: ' | '.join(r['text'] for r in rd(os.path.join(pc.dir, 'fan-auto.json')).get('lost') or [])
    note = lambda: next((h['note'] for h in rd(os.path.join(pc.dir, 'fan-status.json')).get('headers') or [] if h['name'] == 'System Fan #1'), '')
    ok(re.fullmatch(LOST % ('GPU temp', '92.0 C'), lost()) and lost() in note(), 'the status names it: %s' % lost())
    time.sleep(2)
    stop('stop')
    pc.until(lambda: not pc.left(), 6)
    pc.start()
    ok(pc.driven() is not None and not full() and pc.until(full, 5) is None and not lost(), 'Turn off and on ends it')
    nv('92')
    ok(pc.until(full, 60) is not None, 'and the next reading of 92 C counts again')
    nv('60')
    ok(pc.until(lambda: not full() and 'ceiling: released' in pc.log(), 60) is not None, 'a real reading of 60 C ends it')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None and pc.ctl() == Pc.AUTO, 'stopped, every header at the board')
    ids = noted(pc.hw, '.nv')
    ok(ids and not [p for _, p in ids if running(p)], 'no nvidia-smi is left (%d hung)' % len(ids))


@test
def two_gpus(mk):
    """nvidia-smi names two GPUs; the driver library reads neither any more. Only a cool answer for both ends the ceiling"""
    pc = mk(env={'FANCURVE_TEST_NVMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
    full = lambda: pc.ctl()[:2] == ['soft 100', 'soft 100']

    def nv(t):
        for _ in range(50):
            try:
                open(os.path.join(pc.hw, 'nv.txt'), 'w').write(t)
                return
            except OSError:
                time.sleep(0.05)
    nv('50\n92')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 92}})
    pc.start()
    ok(pc.until(full, 15) is not None, 'two GPUs, one at 92 C: both fans at 100%')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})
    for t, what in (('50\n92', 'nvidia-smi says 50 and 92'), ('50\n[N/A]', 'then 50 and no number'), ('50', 'then one line only')):
        nv(t)
        ok(pc.until(lambda: not full(), 6) is None, 'two GPUs, %s: 100%% holds' % what)
    nv('50\n60')
    ok(pc.until(lambda: not full(), 20) is not None, 'two GPUs, 50 and 60: released')


def cooling(mk, **pc_):
    """a PC with its gauges in reach: (pc, set, full, why, lost, percent of System Fan #1)"""
    pc = mk({'headers': pc_.pop('headers')} if 'headers' in pc_ else None, {'FANCURVE_TEST_NVMS': '6000', 'FANCURVE_TEST_HANGMS': '15000'})
    pc.set(**pc_)
    a = lambda: rd(os.path.join(pc.dir, 'fan-auto.json'))
    return (pc, lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], lambda: (a().get('ceiling') or {}).get('why', ''), lambda: ' | '.join(r['text'] for r in a().get('lost') or []),
            lambda: float(pc.ctl()[1].split()[1]) if pc.ctl()[1].startswith('soft') else -1)


GPU = lambda name, t: {'name': name, 'temps': {} if t is None else {'GPU Core': t}}


@test
def every_gpu_by_itself(mk):
    """the GPU that caused the ceiling holds it while it is lost, and ends it with a real reading, whatever the others do"""
    def one(case):
        what, steps = case
        amd, nv = (lambda t: {'gpuAmd': GPU('Radeon', t)}), (lambda t: {'gpu': GPU('GeForce', t)})
        pc, full, why, lost, _ = cooling(mk, **dict(amd(45), **nv(45), **({'gpu2': GPU('GeForce', 45)} if 'gone2' in steps[0][0] else {})))
        smi = os.path.join(pc.hw, 'nv.txt')
        subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
        open(smi, 'w').write('[N/A]')
        pc.start()
        pc.driven()
        got = []
        for act, want in steps:
            for k, v in act.items():
                if k == 'smi':
                    for _ in range(50):
                        try:
                            open(smi, 'w').write(v)
                            break
                        except OSError:
                            time.sleep(0.05)
                elif k == 'kill':
                    kill(pc.loop())
                    time.sleep(3)
                elif k == 'gone2':
                    pc.set(gpu2=GPU('GeForce', v))
                else:
                    pc.set(**(amd if k == 'amd' else nv)(v))
            if want is None:
                time.sleep(2.5)
                continue
            t = pc.until(lambda: full() == want, 60)
            # held is held for a while, not for a moment
            good = t is not None and (not want or pc.until(lambda: not full() and (time.sleep(0.3) or not full()), 5) is None)
            got.append('%s: %s%s' % (act, '100%' if full() else 'curve', '' if good else ' WRONG'))
            if 'named' in what and want:
                got[-1] += '' if re.search(r'GPU \((Radeon|GeForce)\) temp not read since', lost()) else ' NOT NAMED (%s)' % lost()
        return what, not any('WRONG' in g or 'NAMED' in g for g in got), '; '.join(got)
    cases = [
        ('A of 92 C lost, B reads 50 C, named', [({'amd': 92}, None), ({'amd': None, 'nv': 50, 'smi': '50'}, True), ({'amd': 60}, False)]),
        ('A of 60 C lost, B 92 C then 50 C', [({'amd': 60}, None), ({'amd': None}, None), ({'nv': 92}, True), ({'nv': 50}, False)]),
        ('A of 84 C lost (over the line, never the cause), B 92 C then 50 C', [({'amd': 84}, None), ({'amd': None}, None), ({'nv': 92}, True), ({'nv': 50}, False)]),
        ('both over, A lost, B cool: A has to read', [({'amd': 92, 'nv': 93}, True), ({'amd': None, 'nv': 50}, True), ({'amd': 50}, False)]),
        ('NVIDIA 92 C lost, nvidia-smi 45 and 92, then 45 only, then 45 and 50', [({'nv': 92}, True), ({'nv': None, 'smi': '45, GPU-a\n92, GPU-b'}, True), ({'smi': '45, GPU-a'}, True), ({'smi': '45, GPU-a\n50, GPU-b'}, False)]),
        ('two NVIDIA, the hot one lost, nvidia-smi names one, then both cool', [({'gone2': 45, 'nv': 92}, True), ({'nv': None, 'smi': '45, GPU-a'}, True), ({'smi': '45, GPU-a\n50, GPU-b'}, False)]),
        ('A of 92 C lost, the loop ended meanwhile, B 50 C', [({'amd': 92}, True), ({'amd': None, 'nv': 50}, True), ({'kill': 1}, True), ({'amd': 50}, False)]),
    ]
    # one GPU, two sensors: its memory temp never answers for the core temp
    pc, full, why, lost, _ = cooling(mk, gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 92, 'GPU Memory': 50}})
    pc.start()
    pc.until(full, 20)
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Memory': 50}})
    ok(full() and pc.until(lambda: not full(), 7) is None and 'GPU temp not read since' in lost(), 'GPUs: the core temp of 92 C lost, the memory reads 50 C: 100% holds')
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(3) as ex:
        for what, good, t in ex.map(one, cases):
            ok(good, 'GPUs: %s (%s)' % (what, t))


@test
def a_source_keeps_its_sensor(mk):
    """a source name never moves on to another sensor when its own is lost"""
    hd = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['board']}]
    both = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['cpu', 'board']}]
    board = lambda s, p=35: {'board': {'temps': {'PCH': p, 'System': s}}}
    for h, what in ((hd, 'board alone'), (both, 'cpu and board')):
        pc, full, why, lost, pct = cooling(mk, headers=h, **board(70))
        pc.start()
        ok(pc.until(lambda: pct() >= 70, 40) is not None, 'source %s, System 70 C: %g%%' % (what, pct()))
        time.sleep(2)
        was = pct()
        pc.set(**board(None))
        low = []
        pc.until(lambda: pct() >= 0 and low.append(pct()), 7)
        ok(low and min(low) >= was, 'source %s, System lost, PCH 35 C reads: never under %g%% (%g)' % (what, was, min(low or [-1])))
        ok(re.search('board temp not read since', lost()) is not None, '    named: %s' % lost())
        kill(pc.loop())
        ok(pc.until(lambda: pct() >= was, 40) is not None and pc.until(lambda: 0 <= pct() < was, 4) is None, '    the loop ended meanwhile: the same')
        pc.set(**board(40))
        ok(pc.until(lambda: 0 <= pct() < was, 40) is not None and not lost(), '    System reads 40 C again: the curve')
    # the CPU: Core Max stands in for a package temp that never was there, not for one that is lost
    cpu = lambda p, c: {'cpu': {'name': 'Fake CPU', 'temps': dict({'Core Max': c}, **({'CPU Package': p} if p else {}))}}
    pc, full, why, lost, pct = cooling(mk, **cpu(None, 60))
    pc.start()
    ok(pc.driven() is not None and not lost(), 'Core Max alone is the CPU temp')
    pc.set(**cpu(76, 70))
    f = lambda: float(pc.ctl()[0].split()[1]) if pc.ctl()[0].startswith('soft') else -1
    pc.until(lambda: f() >= 80, 15)
    time.sleep(2)
    was = f()
    pc.set(**cpu(None, 35))
    low = []
    pc.until(lambda: f() >= 0 and low.append(f()), 7)
    ok(low and min(low) >= was and 'CPU (package) temp not read since' in lost(), 'the package temp of 76 C is lost, Core Max 35 C: never under %g%% (%g): %s' % (was, min(low or [-1]), lost()))
    pc.set(**cpu(92, 90))
    pc.until(full, 40)
    pc.set(**cpu(None, 50))
    ok(pc.until(lambda: not full(), 7) is None, 'the package temp of 92 C is lost, Core Max 50 C: 100% holds')
    pc.set(**cpu(60, 50))
    ok(pc.until(lambda: not full(), 40) is not None, 'the package reads 60 C: released')


@test
def a_late_sensor_takes_over(mk):
    """the sensor a name asks for has no value in the first polls: it takes over once it reads, and stays the one from then on"""
    hd = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['cpu', 'board']}]
    board = lambda **k: {'board': {'temps': k}}
    for name, first, late, gone in (('System', dict(PCH=35, System=None), dict(PCH=35, System=70), dict(PCH=35, System=None)), ('the first of the board', dict(VRM=None, PCH=35), dict(VRM=70, PCH=35), dict(VRM=None, PCH=35))):
        pc, full, why, lost, pct = cooling(mk, headers=hd, **board(**first))
        pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 45}})
        pc.start()
        pc.until(lambda: pct() > 0, 40)
        time.sleep(3)
        was = pct()
        pc.set(**board(**late))
        ok(pc.until(lambda: pct() >= 70, 40) is not None and was < 60 and not lost(), 'board: %s reads late: %g%% -> %g%%' % (name, was, pct()))
        time.sleep(2)
        was = pct()
        pc.set(**board(**gone))
        ok(pc.until(lambda: 0 <= pct() < was, 6) is None and 'board temp not read' in lost(), '    then lost: %g%% stays, named' % was)
        if name == 'System':
            pc.set(**board(PCH=88, System=None))
            ok(pc.until(lambda: pct() > was, 40) is not None, '    another board sensor gets hotter than its last value: that counts (%g%%)' % pct())
    pc, full, why, lost, _ = cooling(mk, gpu={'name': 'Fake GPU', 'temps': {'GPU Memory': 50}})
    pc.start()
    pc.driven()
    time.sleep(2)
    for t, want, what in (({'GPU Core': 92, 'GPU Memory': 50}, True, 'the core reads 92 C late'), ({'GPU Memory': 50}, True, 'then the core is lost'), ({'GPU Core': 50, 'GPU Memory': 50}, False, 'the core reads 50 C'),
                          ({'GPU Memory': 50}, False, 'lost again, cool'), ({'GPU Memory': 95}, True, 'the memory reads 95 C meanwhile'), ({}, True, 'then nothing reads'), ({'GPU Core': 50, 'GPU Memory': 60}, False, 'the core reads 50 C')):
        pc.set(gpu={'name': 'Fake GPU', 'temps': t})
        good = pc.until(lambda: full() == want, 60) is not None
        ok(good and pc.until(lambda: full() != want and (time.sleep(0.3) or full() != want), 5) is None, 'GPU: %s: %s (%s)' % (what, '100%' if want else 'the curve', why() or 'no ceiling'))
    pc = mk({'autoProfile': {'enabled': True, 'everySec': 1, 'loadSec': 1, 'holdSec': 2, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80}]}})
    g = lambda a, b: {'gpu': {'name': 'GeForce A', 'temps': {'GPU Core': 50}, 'load': {} if a is None else {'GPU Core': a}}, 'gpu2': {'name': 'GeForce B', 'temps': {'GPU Core': 50}, 'load': {} if b is None else {'GPU Core': b}}}
    prof = lambda: rd(os.path.join(pc.dir, 'fan-auto.json')).get('profile')
    pc.set(**g(None, 5))
    pc.start()
    pc.driven()
    time.sleep(2)
    for a, b, want, what in ((95, 5, 'Game', 'the first reads 95% late'), (None, 5, 'Game', 'then it is lost'), (5, 95, 'Balanced', 'it reads 5%, the second 95% (as in 1.x the first counts)'), (None, 5, 'Balanced', 'lost again at 5%'), (None, 95, 'Game', 'the second reads 95% meanwhile')):
        pc.set(**g(a, b))
        ok(pc.until(lambda: prof() == want, 40) is not None and pc.until(lambda: prof() not in (want, None), 5) is None, 'GPU load: %s: %s' % (what, want))


@test
def taken_back_and_hung_once(mk):
    """another tool puts the fan back to auto under the ceiling, and the write that takes it back hangs once"""
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 12}, {'FANCURVE_TEST_RAZERMS': '4000', 'FANCURVE_TEST_HANGMS': '12000', 'FANCURVE_TEST_BATTERY': '1'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    # hangs in the next write only
    open(cli, 'w').write(RAZER.replace('if (Test-Path "$d\\hang")', 'if ($l -match "fan manual|fan rpm" -and (Test-Path "$d\\once")) { Remove-Item "$d\\once"; [IO.File]::WriteAllText("$d\\hung", ""); Start-Sleep 600 }\nif (Test-Path "$d\\hang")'))
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    f = lambda n: os.path.join(pc.dir, n)
    rpm = lambda: open(f('rpm')).read() if os.path.exists(f('rpm')) else ''
    pc.start()
    ok(pc.until(lambda: rpm() == '5000', 40) is not None, 'razer at 95 C: 5000 rpm')
    time.sleep(1)
    open(f('once'), 'w').close()
    os.remove(f('rpm'))
    t = pc.until(lambda: os.path.exists(f('hung')), 60)
    s = pc.until(lambda: rpm() == '5000', 60)
    n = len(re.findall('did not answer in', pc.log()))
    ok(t is not None and s is not None and (s < 11 or n > 1), 'taken back to auto, the write hangs once: 5000 rpm again %.1f s after (12 polls to the next check; %d hung)' % (s or 99, n))
    pc.loop()
    open(f('fan-curve.stop'), 'w').close()
    pc.until(lambda: not pc.left(), 20)


@test
def hangs_everywhere(mk):
    """a driver call that hangs in every program, the watcher's included: the hand-back must not read a sensor"""
    pc = mk(env={'FANCURVE_WORKER': '1'})
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(hang=True)
    handed_back(pc, 10, 'a sensor hangs in every program')
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.start('-Calibrate')
    ok(pc.driven() is not None, 'calibrate: runs under a watcher too')
    pc.loop()
    pc.set(hang=True)
    handed_back(pc, 15, 'calibrate, a sensor hangs')
    ok(pc.p.wait(10) == 3 and not pc.left(), 'calibrate, a sensor hangs: exit 3, nothing left')


@test
def ends_with_its_owner(mk):
    """every mode the watcher starts, free or stuck in a driver call, watcher ended by its handle: gone, the fans safe"""
    for mode, cfg, env in (('', {}, {}), ('-Calibrate', {'perHeader': False, 'calibrateHoldSec': 6}, {'FANCURVE_TEST_BATTERY': '1'})):
        for stuck in (False, True):
            pc = mk(cfg, env)
            pc.start(*([mode] if mode else []))
            pc.driven()
            if mode:
                pc.until(lambda: pc.ctl()[0] not in ('soft 100', '?'), 12)
            pc.left()
            if stuck:
                pc.set(hang=True)
                time.sleep(1.2)
            kill(pc.p.pid)
            t = pc.until(lambda: not pc.left() and pc.ctl() == Pc.AUTO, 8)
            ok(t is not None, '%s%s: its watcher ended: gone with it, every header at the board (%s)' % (mode or 'the loop', ', stuck in a driver call' if stuck else '', '%.1f s' % t if t else '%d left, %s' % (len(pc.left()), ' '.join(pc.ctl()))))


@test
def razer_on_record(mk):
    """a laptop fan this program drives, its state not readable: handed back or driven on, whatever ended and whatever the
    config says by then"""
    def one(a):
        pref, how, later = a
        pc = mk({'backend': pref, 'perHeader': False}, {'FANCURVE_TEST_HANGMS': '9000', 'FANCURVE_TEST_BATTERY': '1'})
        cli = os.path.join(pc.dir, 'razer-cli.ps1')
        open(cli, 'w').write(RAZER)
        json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
        pc.set(headers=[])
        f = os.path.join(pc.dir, 'rpm')

        def rpm():
            try:
                return int(open(f).read())
            except (OSError, ValueError):
                return 0 if not os.path.exists(f) else -1
        pc.start()
        if pc.until(lambda: rpm() > 0, 40) is None:
            return a, False, 'did not start'
        was = rpm()
        lp = pc.loop()
        open(os.path.join(pc.dir, 'noread'), 'w').close()
        pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
        if later:
            json.dump(dict(json.load(open(pc.cfg)), backend=later), open(pc.cfg, 'w'))
        if how != 'loop':
            kill(pc.p.pid)
        if how != 'watcher':
            kill(lp)
        if how == 'both':
            pc.until(lambda: not pc.left(), 5)
            ok_ = pc.run('-RestoreAuto').returncode == 0 and rpm() == 0
            pc.start()
            pc.until(lambda: ' cpu=95' in pc.log().split('restore-auto')[-1], 40)
        else:
            ok_ = pc.until(lambda: rpm() in (0, 5000), 20) is not None
        # and it is never left at the old speed afterwards
        t0 = time.time()
        while how == 'loop' and not later and time.time() - t0 < 40 and rpm() != 5000:
            time.sleep(0.1)
        end = rpm()
        pc.left()
        open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
        gone = pc.until(lambda: not pc.left(), 40) is not None
        return a, ok_ and gone and end in ((5000,) if how == 'loop' and not later else (0, 5000)) and rpm() == 0 and (how == 'loop' or 'razer' not in rd(os.path.join(pc.dir, 'fan-defaults.json'))), 'before %d rpm, then %d, stopped %d' % (was, end, rpm())
    from concurrent.futures import ThreadPoolExecutor
    todo = [(p, h, '') for p in ('auto', 'razer') for h in ('loop', 'watcher', 'both')] + [('auto', 'loop', 'none'), ('auto', 'both', 'lhm')]
    with ThreadPoolExecutor(3) as ex:
        for (p, h, l), good, t in ex.map(one, todo):
            ok(good, 'razer, state not read, backend %s, %s ended%s: auto or 5000 rpm (%s)' % (p, h, ', the config says %s by then' % l if l else '', t))


@test
def single_curve_one_fails(mk):
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[:2] == ['auto 40', 'soft 100'], 14) is not None and 'headers: CPU Fan: 3 errors in a row' in pc.log(), 'single curve, one header refuses at 95 C: the other one at 100%%, that one back at the board (%s)' % ' '.join(pc.ctl()))
    pc.set(failSet=[])
    ok(pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 4) is not None, 'single curve: it takes a write again: 100% at the next poll')
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 6, 'single curve, stopped')


@test
def one_header_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[1] == 'soft 100', 10) is not None, 'one header fails at 95 C: the other one runs at 100%')
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40', 8) is not None and 'headers: CPU Fan: 3 errors in a row' in pc.log(), 'one header fails at 95 C: it is back at the board and the log names it')
    ok(pc.until(lambda: pc.ctl()[1] != 'soft 100', 5) is None, 'one header fails at 95 C: the other one stays at 100%')
    pc.set(failSet=[])
    t = pc.until(lambda: pc.ctl()[0] == 'soft 100', 4)
    ok(t is not None, 'it takes a write again: 100%% at the next poll (%.1f s)' % (t or 99))


@test
def no_growth(mk):
    # the hang limit of the product: at the 3 s of the other tests a busy PC alone can end the loop that is measured here
    pc = mk(env={'FANCURVE_TEST_HANGMS': '10000'})
    # 6 starts and stops, then one long run: processes, handles, threads and memory stay where they were
    for _ in range(6):
        pc.start()
        pc.driven()
        pc.loop()
        open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
        pc.until(lambda: not pc.left(), 6)
    ok(not pc.left() and pc.ctl() == Pc.AUTO, 'growth: 6 starts and stops leave no process and every header at the board')
    pc.start()
    pc.driven()
    a = pc.loop()
    time.sleep(8)
    u, w = usage(a), usage(pc.p.pid)
    time.sleep(25)
    v, x = usage(a), usage(pc.p.pid)
    ok(v[2] <= u[2] + 1 and v[3] <= u[3] and x[2] <= w[2] + 1 and x[3] <= w[3], 'growth: 25 polls: loop handles %d -> %d, threads %d -> %d; watcher handles %d -> %d, threads %d -> %d' % (u[2], v[2], u[3], v[3], w[2], x[2], w[3], x[3]))
    ok(v[0] + x[0] < 15e6 and v[0] - u[0] < 300e3, 'memory: loop %.1f MB + watcher %.1f MB private (target under 15 MB together), change %.0f KB in 25 polls' % (v[0] / 1e6, x[0] / 1e6, (v[0] - u[0]) / 1e3))
    ok((v[4] - u[4] + x[4] - w[4]) / 25 < 0.01, 'cpu: %.2f%% of one core at 1 s polls (3 s is the default)' % ((v[4] - u[4] + x[4] - w[4]) / 25 * 100))


@test
def clock_set(mk):
    """the PC's clock is set back or forward by an hour while the loop runs: no wait of the loop gets longer"""
    cfg = {'profiles': {'Balanced': {'cpuTargetC': 70, 'gpuTargetC': 78, 'learnDownPct': 20}},
           'autoProfile': {'enabled': True, 'holdSec': 2, 'everySec': 2, 'loadSec': 2, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80, 'processes': []}]}}
    names = ('CPU Fan', 'System Fan #1')
    learned = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {n: -15 for n in names}}, 'floors': {}, 'sens': {}, 'tau': {},
               'targets': {'Balanced': {n: {'cpu': 70, 'gpu': 78, 'board': 55} for n in names}}}
    pcs = []
    for by in (0, -3600, 3600):
        f = os.path.join(tempfile.gettempdir(), 'fancurve-clock-%s' % uuid.uuid4().hex)
        open(f, 'w').write('0')
        pc = mk(cfg, {'FANCURVE_TEST_CLOCK': f})
        json.dump(learned, open(os.path.join(pc.dir, 'fan-learn.json'), 'w'))
        pc.start()
        pcs.append((by, f, pc))
    for by, f, pc in pcs:
        pc.driven()
    time.sleep(4)
    for by, f, pc in pcs:
        open(f, 'w').write(str(by))
    time.sleep(1)
    for by, f, pc in pcs:
        pc.set(cpu={'name': 'C', 'temps': {'Core (Tctl/Tdie)': 79}})
    for by, f, pc in pcs:
        ok(pc.until(lambda: 'trim back to 0' in pc.log(), 25) is not None, 'clock set by %+d s, then 79 C with a target of 70: the learned trim is gone in time' % by)
    for by, f, pc in pcs:
        pc.set(gpu={'name': 'G', 'temps': {'GPU Core': 60}, 'load': {'GPU Core': 95}})
    for by, f, pc in pcs:
        ok(pc.until(lambda: ' -> Game' in pc.log(), 10) is not None, 'clock set by %+d s, then GPU load 95%%: Game in time' % by)
    for by, f, pc in pcs:
        os.remove(f)


@test
def clock_log(mk):
    """the PC's clock is set back by an hour: the thermal log goes on being written"""
    f = os.path.join(tempfile.gettempdir(), 'fancurve-clock-%s' % uuid.uuid4().hex)
    open(f, 'w').write('0')
    pc = mk({'thermalLogEverySec': 5}, {'FANCURVE_TEST_CLOCK': f})
    pc.start()
    pc.driven()
    csv = os.path.join(pc.dir, 'thermal-log.csv')
    size = lambda: os.path.getsize(csv) if os.path.exists(csv) else 0
    ok(pc.until(size, 10) is not None, 'the thermal log is written')
    time.sleep(8)
    open(f, 'w').write('-3600')
    time.sleep(1.5)
    n = size()
    ok(pc.until(lambda: size() > n, 12) is not None, 'clock set back by an hour: the thermal log gets its next row in time')
    os.remove(f)


@test
def second_instance(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    r = pc.run()
    ok(r.returncode == 0 and 'another instance runs' in r.stdout, 'a second start leaves the first alone')
    ok(pc.run('-RestoreAuto').returncode == 4 and pc.ctl()[0].startswith('soft'), '-RestoreAuto while the loop runs: exit 4, nothing changed')


@test
def busiest_programs(mk):
    pc = mk({'cpuWatch': {'tempC': 1, 'loadPct': 1, 'cooldownSec': 1, 'top': 3}})
    pc.start()
    f = os.path.join(pc.dir, 'cpu-watch.log')
    ok(pc.until(lambda: os.path.exists(f) and ' top: ' in open(f).read(), 8) is not None, 'busiest programs: cpu-watch.log is next to the config, where the window reads it')
    ok(not os.path.exists(os.path.join(os.path.dirname(os.path.abspath(pc.exe)), 'cpu-watch.log')), 'busiest programs: none next to the program')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None, 'busiest programs: stopped, nothing left')


@test
def bad_config(mk):
    pc = mk()
    good = open(pc.cfg).read()
    open(pc.cfg, 'w').write('{"curve": [')
    pc.start()
    ok(pc.until(lambda: 'started again in' in pc.log(), 6) is not None and not os.path.exists(os.path.join(pc.hw, '0.ctl')), 'broken config at start: no fan is touched, tried again after a pause')
    open(pc.cfg, 'w').write(good)
    ok(pc.driven() is not None, 'broken config fixed: the loop comes up by itself')


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--only', default='')
    a = ap.parse_args()
    for t in tests:
        if not re.search(a.only, t.__name__):
            continue
        pcs = []

        def mk(cfg=None, env=None):
            pcs.append(Pc(os.path.abspath(a.exe), cfg, env))
            return pcs[-1]
        mk.exe = os.path.abspath(a.exe)
        was = bad
        try:
            t(mk)
        except Exception as e:
            ok(False, '%s: %r' % (t.__name__, e))
        for p in pcs if bad > was else []:
            # why: what the watcher of that PC had to do
            print('     log: ' + ' | '.join(l[11:160] for l in p.log().splitlines() if 'watcher:' in l or ' error' in l)[:1500])
        for p in pcs:
            # the loops too, and time to be gone on a busy PC
            if hasattr(p, 'p'):
                p.loop()
            p.end()
            if p.until(lambda: not p.left(), 5) is None:
                ok(False, '%s: a process is left' % t.__name__)
    print('%d failed' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
