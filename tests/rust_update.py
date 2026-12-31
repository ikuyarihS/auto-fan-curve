"""Tests of the update on a simulated PC (FANCURVE_FAKE_HW) with a server on this PC in the place of GitHub. The programs are
copied into a folder of their own, a folder stands for the fan task (it really starts the engine of that copy). No hardware,
no admin rights, no scheduled task, nothing of an installed copy is touched, no visible window.

  py -3 tests/rust_update.py --dir <folder> --newer <folder> <folder> [--only <text>]      exit 0 = all pass

--dir: fan-curve.exe and FanCurveApp.exe of this tree. --newer: the same two built twice more from a copy of the tree, with a
higher and a still higher version in Cargo.toml. The engines that are broken on purpose are built here with rustc.
"""
import argparse, ctypes, hashlib, http.server, io, json, os, re, shutil, struct, subprocess, sys, tempfile, threading, time, zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rust_faults as F
from rust_faults import OWN, Blade, Pc, Think, children, k32, kill, own, rd, running

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
HIDE = 0x08000000
ENGINE, APP = 'fan-curve.exe', 'FanCurveApp.exe'
# the owner's files: an update never writes them
MINE = {'fan-control.json': '{\n  "learning": false,\n  "note": "mine \u00e9"\n}\r\n', 'fan-learn.json': '{"version":1,"note":"learned"}', 'room.txt': 'x'}
BROKEN = r'''
#![windows_subsystem = "console"]
use std::io::Write;
fn main() {
    let v = concat!("<afc-ver", "sion fan-curve.exe NEW>");
    std::hint::black_box("<afc-version fan-curve.exe NEW>");
    let a: Vec<String> = std::env::args().collect();
    if a.iter().any(|a| a == "-Version") {
        println!("{v}");
        return;
    }
    match "HOW" {
        "ends" => std::process::exit(1),
        "hangs" => std::thread::sleep(std::time::Duration::from_secs(120)),
        // blind: says it runs, but drives no fan. once: one good word, then it hangs. fades: good for a while, then it lets go
        // of the fans. crashes: two good words, then it ends
        how => {
            let d = std::env::current_exe().unwrap().parent().unwrap().join("update");
            let mut n = 0;
            loop {
                if d.join("ask").exists() {
                    n += 1;
                    let good = how != "blind" && !(how == "fades" && n > 15);
                    let t = format!("{{\"version\":\"NEW\",\"pid\":{},\"fan\":\"{}\",\"n\":{},\"ours\":{good},\"hot\":false,\"calm\":true,\"every\":1,\"beat\":{n}}}", std::process::id(), if good { "lhm" } else { "none" }, if good { 2 } else { 0 });
                    std::fs::File::create(d.join("alive.new")).unwrap().write_all(t.as_bytes()).unwrap();
                    let _ = std::fs::rename(d.join("alive.new"), d.join("alive.json"));
                    if how == "once" {
                        std::thread::sleep(std::time::Duration::from_secs(120));
                    }
                    if how == "crashes" && n == 2 {
                        std::process::exit(1);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        }
    }
}
'''
sha = lambda b: hashlib.sha256(b).hexdigest()
tests = []


def test(f):
    tests.append(f)
    return f


ok = lambda c, what: F.ok(c, what)


class Versions:
    """the programs of --dir, and the same as other versions"""

    def __init__(self, d, newer, work):
        self.work, self.exes, self.made = work, {}, {}
        for x in [d] + newer:
            e = {n: open(os.path.join(x, n), 'rb').read() for n in (ENGINE, APP)}
            self.exes[re.search(rb'<afc-version FanCurveApp.exe ([\d.]+)>', e[APP]).group(1).decode()] = e
        self.old, *self.up = self.exes
        self.lower = '1.9.0'

    def of(self, n, v):
        # one that is never started may be only named so
        return self.exes[v][n] if v in self.exes else self.exes[self.old][n].replace(self.old.encode(), v.encode())

    def broken(self, v, how):
        if (v, how) not in self.made:
            s, e = os.path.join(self.work, 'b.rs'), os.path.join(self.work, 'b.exe')
            open(s, 'w').write(BROKEN.replace('NEW', v).replace('HOW', how))
            subprocess.run([os.environ.get('RUSTC', 'rustc'), '-O', '-o', e, s], check=True, creationflags=HIDE, timeout=120, capture_output=True)
            self.made[v, how] = open(e, 'rb').read()
        return self.made[v, how]

    def files(self, v, engine=None):
        return {ENGINE: engine or self.of(ENGINE, v), APP: self.of(APP, v), 'README.md': b'readme of ' + v.encode(), 'pawnio\\LpcIO.bin': b'module ' + v.encode(), 'licences\\MIT.txt': b'MIT', 'licences\\OF-%s.txt' % v: b'new'}


def zipped(files, more=()):
    b = io.BytesIO()
    with zipfile.ZipFile(b, 'w', zipfile.ZIP_DEFLATED) as z:
        for n, d in list(files.items()) + list(more):
            z.writestr(zipfile.ZipInfo(n), d, zipfile.ZIP_DEFLATED)
            # as PowerShell's Compress-Archive writes them
            z.filelist[-1].filename = n
    return b.getvalue()


class GitHub:
    """/releases and /download/<tag>/<asset> on 127.0.0.1"""

    def __init__(self):
        self.list, self.zips, self.asked, self.cut, self.slow = [], {}, [], None, 0
        me = self

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                me.asked.append(self.path)
                b = json.dumps(me.list).encode() if self.path == '/releases' else me.zips.get(self.path)
                self.send_response(200 if b else 404)
                self.send_header('Content-Length', str(len(b or b'')))
                self.end_headers()
                b = b or b''
                part = b if self.path == '/releases' or me.cut is None else b[:me.cut]
                for i in range(0, len(part), 65536):
                    self.wfile.write(part[i:i + 65536])
                    time.sleep(me.slow)

            def log_message(self, *a):
                pass
        self.s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
        self.url = 'http://127.0.0.1:%d' % self.s.server_address[1]
        threading.Thread(target=self.s.serve_forever, daemon=True).start()

    def offer(self, v, files, digest=None, z=None):
        z = z or zipped(files)
        n = 'auto-fan-curve-rust-%s.zip' % v
        self.zips['/download/rust-v%s/%s' % (v, n)] = z
        self.list.append({'tag_name': 'rust-v' + v, 'draft': False, 'assets': [{'name': n, 'size': len(z), 'digest': 'sha256:' + (digest or sha(z)), 'browser_download_url': 'http://127.0.0.1:1/never'}]})


class Upd(Pc):
    """a simulated PC with an installed copy: the programs in "Program Files", the settings one folder up"""

    def __init__(self, vs, cfg=None, env=None, home='Program Files (x86)'):
        super().__init__(None, dict({'autoProfile': {'enabled': False}}, **(cfg or {})), env)
        self.vs, self.hub = vs, GitHub()
        self.home = os.path.join(self.dir, home)
        self.exe, self.app = os.path.join(self.home, ENGINE), os.path.join(self.home, APP)
        self.old = {n.replace('\\', '/'): b for n, b in vs.files(vs.old).items() if 'OF-' not in n}
        for n, b in self.old.items():
            p = os.path.join(self.home, n)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            open(p, 'wb').write(b)
        for n, t in MINE.items():
            open(os.path.join(self.dir, n), 'w', encoding='utf-8', newline='').write(t)
        self.task = os.path.join(self.dir, 'task')
        os.mkdir(self.task)
        open(os.path.join(self.task, 'real'), 'w').close()
        self.env.update(FANCURVE_TEST_TASKDIR=self.task, FANCURVE_TEST_TASK='FanCurveTest-update', FANCURVE_TEST_APP=self.env['FANCURVE_TEST_MUTEX'][:8], FANCURVE_TEST_UPDATE=self.hub.url, FANCURVE_TEST_FULLSCREEN='0', FANCURVE_TEST_RECORDING='0')
        self.env.update(env or {})
        self.gaps, self.watching = [], False

    def start(self, *a):
        p = super().start(*a)
        open(os.path.join(self.task, 'pid.txt'), 'w').write(str(p.pid))
        self.mine = self.settings()
        return p

    def driven(self):
        t = self.until(self.soft, 15)
        # the first start of an engine writes the fans it found into the config
        self.mine = self.settings()
        return t

    def settings(self):
        return {n: open(os.path.join(self.dir, n), 'rb').read() for n in list(MINE) + ['fan-curve.json']}

    def updater(self, verb, exe=None, wait=True, **env):
        p = subprocess.Popen([exe or self.app, '--updater', verb], env=dict(self.env, **env), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, creationflags=HIDE)
        own(p.pid)
        self.pids.add(p.pid)
        if not wait:
            return p
        p.wait(200)
        self.engine()
        return p.returncode

    def engine(self):
        """the engine that the stand-in task runs now"""
        try:
            pid = int(open(os.path.join(self.task, 'pid.txt')).read())
        except (OSError, ValueError):
            return None
        if own(pid, exe=self.exe):
            self.pids.add(pid)
            self.pids.update(children(pid, self.exe))
            # the window under test looks for the loop of this one
            self.p = type('P', (), {'pid': pid})
        return pid if running(pid) else None

    state = lambda s: rd(os.path.join(s.home, 'update', 'state.json'))
    book = lambda s: rd(os.path.join(s.home, 'update', 'journal.json'))
    recovery = lambda s: os.path.join(s.task, 'recovery.txt')

    def files(self):
        v = {}
        for r, ds, fs in os.walk(self.home):
            if os.path.normcase(r) == os.path.normcase(self.home) and 'update' in ds:
                ds.remove('update')
            for f in fs:
                p = os.path.join(r, f)
                v[os.path.relpath(p, self.home).replace('\\', '/')] = open(p, 'rb').read()
        return v

    def says(self):
        r = subprocess.run([self.exe, '-Version'], env=self.env, capture_output=True, text=True, creationflags=HIDE, timeout=20)
        return re.search(r'([\d.]+)>', r.stdout).group(1)

    def watch(self, driven):
        """from now on: how long the fans were not driven, longest first"""
        self.watching = True
        self.gaps = []

        def go():
            t = None
            while self.watching:
                d = driven()
                if not d and t is None:
                    t = time.time()
                if d and t is not None:
                    self.gaps.append(time.time() - t)
                    t = None
                time.sleep(0.05)
            if t is not None:
                self.gaps.append(time.time() - t)
        self.th = threading.Thread(target=go, daemon=True)
        self.th.start()

    def gap(self):
        self.watching = False
        self.th.join()
        return max(self.gaps + [0])

    soft = lambda s: all(c.startswith('soft') for c in s.ctl()[:2])

    def is_old(self, what, driven=None):
        ok(self.files() == self.old, '%s: every program file is the old one again' % what)
        self.is_whole(what, driven)

    def is_new(self, what, v, files, driven=None):
        want = dict(self.old, **{n.replace('\\', '/'): b for n, b in files.items()})
        ok(self.files() == want and self.says() == v, '%s: every program file is the one of %s' % (what, v))
        self.is_whole(what, driven)

    def is_whole(self, what, driven=None):
        ok(self.settings() == self.mine, '%s: the settings are the same byte for byte' % what)
        ok(self.until(driven or self.soft, 15) is not None and self.engine() is not None, '%s: the engine drives the fans' % what)
        ok(self.ctl()[2:] == Pc.AUTO[2:] or not self.pc['headers'], '%s: pump and empty header never written' % what)
        b = self.book()
        ok(not b.get('open') and not os.path.exists(self.recovery()), '%s: nothing is open, the task that looks after it is gone' % what)
        ok(not os.path.exists(os.path.join(self.home, 'update', 'new')) and not os.path.exists(os.path.join(self.home, 'update', 'ask')), '%s: nothing is left over' % what)

    def end(self):
        self.watching = False
        self.engine()
        super().end()
        self.hub.s.shutdown()
        self.hub.s.server_close()


def offered(mk, engine=None, cfg=None, env=None):
    pc = mk(cfg, env)
    v = pc.vs.up[0]
    f = pc.vs.files(v, engine and pc.vs.broken(v, engine))
    pc.hub.offer(v, f)
    pc.start()
    ok(pc.driven() is not None, 'the installed %s drives the fans' % pc.vs.old)
    return pc, v, f


@test
def update_and_back(mk):
    pc, v, f = offered(mk)
    pc.watch(pc.soft)
    t0 = time.time()
    p = pc.updater('now', wait=False)
    seen = set()
    while p.poll() is None and time.time() - t0 < 100:
        seen.add(pc.state().get('phase'))
        time.sleep(0.003)
    g, s = pc.gap(), pc.state()
    ok(p.returncode == 0 and s.get('result') == 'updated' and s.get('text') == 'Updated to %s.' % v and s.get('version') == v and s.get('previous') == pc.vs.old and s.get('phase') == '', 'update: done in %.1f s, says %s' % (time.time() - t0, s.get('text')))
    ok({'download', 'check', 'install'} <= seen, 'update: the steps are told (%s)' % ', '.join(sorted(x for x in seen if x)))
    ok(g < 15, 'update: the board ran the fans itself for %.1f s' % g)
    pc.is_new('update', v, f)
    ok(all(a in ('/releases', '/download/rust-v%s/auto-fan-curve-rust-%s.zip' % (v, v)) for a in pc.hub.asked), 'update: only the list and the one file were asked for, never an address out of the list')
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'none' and pc.state()['text'].startswith('Up to date'), 'again: up to date')
    pc.watch(pc.soft)
    ok(pc.updater('back') == 0 and pc.state()['result'] == 'back' and pc.state()['version'] == pc.vs.old and pc.state()['previous'] == v, 'go back: %s (%.1f s with the board)' % (pc.state().get('text'), pc.gap()))
    want = dict(pc.old, **{'licences/OF-%s.txt' % v: b'new'})
    ok(pc.files() == want, 'go back: the files of %s are in place' % pc.vs.old)
    pc.is_whole('go back')
    ok(v in pc.book()['bad'], 'go back: %s is not put in again by itself' % v)
    n = sorted(x for x in os.listdir(os.path.join(pc.home, 'update')) if x[0].isdigit())
    ok(n == [v], 'one version is kept (%s)' % n)


@test
def refused(mk):
    """whatever is wrong with a release: the installed copy is not touched, the engine is not even stopped"""
    v, low = VS.up[0], VS.lower
    good = VS.files(v)
    z = zipped(good)
    broken = bytearray(z)
    broken[len(z) // 2] ^= 0x55

    def case(name, says, set, code=1, **env):
        pc = mk()
        set(pc.hub)
        pc.start()
        pc.driven()
        was = pc.engine()
        c = pc.updater('now', **env)
        s = pc.state()
        ok(c == code and says in s.get('text', ''), '%s: refused, says "%s" (%d)' % (name, s.get('text'), c))
        ok(pc.engine() == was and pc.soft() and pc.files() == pc.old and pc.settings() == pc.mine and not pc.book() and not os.path.exists(pc.recovery()), '%s: nothing was touched, the same engine drives on' % name)
        return pc
    case('wrong hash', 'does not match the SHA-256', lambda h: h.offer(v, good, digest='0' * 64))
    case('no hash', 'no release that can be installed', lambda h: (h.offer(v, good), h.list[0]['assets'][0].pop('digest')))
    p = case('lower version', 'Up to date', lambda h: h.offer(low, VS.files(low)), code=0)
    ok(p.hub.asked == ['/releases'], 'lower version: not even fetched')
    case('same version', 'Up to date', lambda h: h.offer(VS.old, VS.files(VS.old)), code=0)
    case('broken zip', 'zip', lambda h: h.offer(v, None, z=bytes(broken)))
    case('no zip at all', 'zip', lambda h: h.offer(v, None, z=b'<html>' + b'x' * 5000))
    case('cut download', 'download', lambda h: (h.offer(v, good), setattr(h, 'cut', len(z) // 3)))
    case('other version inside', 'not ' + v, lambda h: h.offer(v, dict(good, **{ENGINE: VS.of(ENGINE, VS.old)})))
    case('another program inside', 'does not belong there', lambda h: h.offer(v, dict(good, **{'evil.dll': b'x'})))
    case('a setting inside', 'does not belong there', lambda h: h.offer(v, dict(good, **{'fan-curve.json': b'{}'})))
    case('a way out of the folder', 'does not belong there', lambda h: h.offer(v, dict(good, **{'..\\x.txt': b'x'})))
    case('two files of one name', 'twice', lambda h: h.offer(v, None, z=zipped(good, [('README.md', b'second')])))
    case('two names that are one file here', 'twice', lambda h: h.offer(v, None, z=zipped(good, [('readme.MD', b'second')])))
    case('another name', 'no release that can be installed', lambda h: (h.offer(v, good), h.list[0]['assets'][0].update(name='fan.zip')))
    case('the file is not there', 'answered 404', lambda h: (h.offer(v, good), h.zips.clear()))
    case('no network', 'cannot be reached', lambda h: (h.s.shutdown(), h.s.server_close()))


@test
def no_admin(mk):
    pc, v, f = offered(mk)
    was = pc.engine()
    r = subprocess.run([pc.app, '--updater', 'now'], env=dict(pc.env, FANCURVE_TEST_NOADMIN='1'), capture_output=True, text=True, creationflags=HIDE, timeout=30)
    ok(r.returncode == 5 and 'needs admin rights' in r.stderr, 'no admin rights: ends with 5, says so')
    # without the test server either: a real start by an ordinary user
    r = subprocess.run([pc.app, '--updater', 'now'], env={k: x for k, x in pc.env.items() if k != 'FANCURVE_TEST_UPDATE'}, capture_output=True, text=True, creationflags=HIDE, timeout=30)
    ok(r.returncode == 5, 'no admin rights, no test: the same')
    ok(pc.engine() == was and pc.files() == pc.old and not os.path.exists(os.path.join(pc.home, 'update')) and not pc.hub.asked, 'no admin rights: nothing touched, nothing asked')


@test
def new_engine_is_bad(mk):
    for how, why, most in (('ends', 'ended', 25), ('hangs', 'said nothing', 45), ('blind', 'does not drive the fans', 45), ('once', 'stopped', 60), ('fades', 'does not drive the fans', 60), ('crashes', 'ended', 60)):
        pc, v, f = offered(mk, how)
        pc.watch(pc.soft)
        c = pc.updater('now')
        g, s = pc.gap(), pc.state()
        ok(c == 1 and s['result'] == 'undone' and why in s['text'] and s['text'].startswith('%s did not work here (' % v) and '), so %s is back.' % pc.vs.old in s['text'] and s['version'] == pc.vs.old, 'the new engine %s: "%s"' % (how, s['text']))
        ok(g < most, 'the new engine %s: %.1f s until the old one drives again' % (how, g))
        pc.is_old('the new engine %s' % how)
        ok(v in pc.book()['bad'], 'the new engine %s: %s is not tried again by itself' % (how, v))


@test
def power_cut(mk):
    """the power goes at each step; after it the PC starts what it finds: the fan task, and the task that looks after the update"""
    steps = ['staged', 'journal', 'stopped', 'README.md', 'pawnio/LpcIO.bin', ENGINE, 'engine', 'tried', APP, 'app', 'done']
    for step in steps:
        pc, v, f = offered(mk)
        c = pc.updater('now', FANCURVE_TEST_CUT=step)
        ok(c == 77, 'cut at %s' % step)
        for p in pc.left():
            kill(p[0])
        ok(pc.until(lambda: not pc.left(), 5) is not None, 'cut at %s: nothing runs' % step)
        rec = open(pc.recovery()).read().strip() if os.path.exists(pc.recovery()) else None
        ok((rec is not None) == (step not in ('staged', 'journal')), 'cut at %s: %s' % (step, 'a task looks after it' if rec else 'nothing was changed yet'))
        # the PC is on again: the fan task starts whatever engine is there now
        mine = pc.mine
        pc.start()
        ok(pc.driven() is not None, 'cut at %s: the engine that is there drives the fans at once' % step)
        ok(pc.settings() == mine, 'cut at %s: the settings survive' % step)
        if step == 'tried':
            # and once more in the middle of the way back
            ok(pc.updater('recover', rec, FANCURVE_TEST_CUT='undone') == 77 and pc.book()['open'] and os.path.exists(pc.recovery()), 'cut at %s, and again on the way back: still open' % step)
        if rec:
            c = pc.updater('recover', rec)
            ok(c == 0, 'cut at %s: put right' % step)
        elif step == 'journal':
            # no task yet; the next update of any kind puts it right
            ok(pc.updater('now') == 0, 'cut at %s: put right by the next try' % step)
        s = pc.state()
        if step == 'done':
            ok(s['result'] == 'updated' and s['version'] == v, 'cut at done: the new version stays (%s)' % s['text'])
            pc.is_new('cut at done', v, f)
        elif step == 'staged':
            ok(pc.files() == pc.old, 'cut at staged: the old files')
            ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'cut at staged: the next try installs it')
            pc.is_new('cut at staged', v, f)
        else:
            ok(s['result'] == 'undone' and 'interrupted' in s['text'], 'cut at %s: says "%s"' % (step, s['text']))
            pc.is_old('cut at %s' % step)
            ok(v not in pc.book()['bad'] and v in pc.book()['cuts'], 'cut at %s: one more try is allowed' % step)
        if step == 'engine':
            ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'cut at engine: the next try installs it')
            pc.is_new('after a cut', v, f)
        pc.end()


FAST = '1500,1500,86400000,1000'


def auto(mk, on=True, **k):
    env = dict({'FANCURVE_TEST_UPDATEMS': FAST}, **k.pop('env', {}))
    pc, v, f = offered(mk, env=env, **k)
    if on:
        t = json.loads(MINE['fan-control.json'])
        json.dump(dict(t, autoUpdate=True), open(os.path.join(pc.dir, 'fan-control.json'), 'w'))
        pc.mine = pc.settings()
    return pc, v, f


@test
def by_itself(mk):
    pc, v, f = auto(mk, on=False)
    time.sleep(8)
    ok(not pc.hub.asked, 'switch off: nobody asks GitHub')
    r = subprocess.run([pc.app, '--update', 'auto', 'on'], env=pc.env, capture_output=True, text=True, creationflags=HIDE, timeout=20)
    ok('auto=on' in r.stdout and rd(os.path.join(pc.dir, 'fan-control.json')).get('autoUpdate') is True, 'switch on: saved')
    pc.mine = pc.settings()
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 60) is not None, 'switch on: the engine installs %s by itself (%s)' % (v, pc.state()))
    pc.until(lambda: not os.path.exists(pc.recovery()), 5)
    pc.engine()
    pc.is_new('by itself', v, f)
    ok(pc.state()['by'] == 'auto' and 'a calm moment' in pc.log() and ('-> %s (auto)' % v) in pc.log(), 'by itself: the log tells it')
    n = len(pc.hub.asked)
    time.sleep(8)
    ok(len(pc.hub.asked) == n, 'by itself: the next look is a day away')
    subprocess.run([pc.app, '--update', 'auto', 'off'], env=pc.env, creationflags=HIDE, timeout=20, stdout=subprocess.DEVNULL)
    ok('autoUpdate' not in rd(os.path.join(pc.dir, 'fan-control.json')), 'switch off again: saved')


@test
def moments(mk):
    hot = {'cpu': {'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 78}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}}}
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': FAST})
    cool = {'cpu': pc.pc['cpu']}
    v = VS.up[0]
    f = VS.files(v)
    pc.hub.offer(v, f)
    pc.set(**hot)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()
    time.sleep(9)
    ok(not pc.hub.asked and not pc.state(), 'hot: it does not even look')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 50}, 'load': {'GPU Core': 95}}, **cool)
    time.sleep(8)
    ok(not pc.hub.asked, 'cool, but the graphics card works: it waits')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 50}, 'load': {'GPU Core': 10}})
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 60) is not None, 'cool and calm: it goes on by itself')
    pc.engine()
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': FAST, 'FANCURVE_TEST_FULLSCREEN': '1'})
    pc.hub.offer(v, f)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()
    time.sleep(10)
    ok('a calm moment' in pc.log() and not pc.hub.asked and pc.files() == pc.old, 'a full screen program in front: it waits')
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': '600000,1000,86400000,1000'})
    pc.hub.offer(v, f)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()
    time.sleep(8)
    ok(not pc.hub.asked, 'just started: it waits')
    # by hand at a limit: waits, says so, goes on when it is cooler
    pc, v, f = offered(mk)
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 97}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}})
    ok(pc.until(lambda: re.search('ceiling: .* at or over', pc.log()), 20) is not None, 'by hand while it is hot: the limit is reached')
    p = pc.updater('now', wait=False)
    ok(pc.until(lambda: pc.state().get('phase') == 'wait', 30) is not None and pc.files() == pc.old, 'by hand while it is hot: waits and says so')
    time.sleep(3)
    ok(p.poll() is None and pc.files() == pc.old, 'by hand while it is hot: still waits')
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 55}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}})
    try:
        p.wait(90)
    except subprocess.TimeoutExpired:
        pass
    ok(p.poll() == 0 and pc.state()['result'] == 'updated', 'by hand: cooler, so it goes on (%s)' % pc.state().get('phase'))
    pc.engine()


@test
def bad_version_by_itself(mk):
    pc, v, f = auto(mk, engine='ends')
    ok(pc.until(lambda: pc.state().get('result') == 'undone', 90) is not None, 'by itself, a bad version: the old one is back')
    pc.until(lambda: not os.path.exists(pc.recovery()), 5)
    pc.engine()
    pc.is_old('by itself, a bad version')
    ok(v in pc.book()['bad'], 'by itself, a bad version: not tried again')
    s = pc.state()
    # the next day
    s['looked'] = '2026-01-01T00:00:00'
    json.dump(s, open(os.path.join(pc.home, 'update', 'state.json'), 'w'))
    n = pc.log().count('is taken out again')
    ok(pc.until(lambda: pc.hub.asked.count('/releases') > 1 and not pc.state().get('phase'), 40) is not None, 'the next day: it looks again')
    time.sleep(3)
    ok(pc.log().count('is taken out again') == n and pc.state()['result'] == 'undone' and pc.files() == pc.old, 'the next day: left alone, and the card still says why')
    v2 = VS.up[1]
    pc.hub.offer(v2, VS.files(v2))
    s = pc.state()
    s['looked'] = '2026-01-01T00:00:00'
    json.dump(s, open(os.path.join(pc.home, 'update', 'state.json'), 'w'))
    ok(pc.until(lambda: pc.state().get('result') == 'updated' and pc.state().get('version') == v2, 60) is not None, 'a newer one: installed by itself')
    pc.engine()


NO_CPU = {'name': 'Fake CPU', 'temps': {}, 'power': {}, 'load': {'CPU Total': 5}}


def hold(path, share=1):
    """another program (a virus scanner) reads the file and lets nobody replace it; share 0: nor read or start it"""
    k32.CreateFileW.restype = ctypes.c_void_p
    h = k32.CreateFileW(path, 0x80000000, share, None, 3, 0, None)
    return ctypes.c_void_p(h) if h not in (None, ctypes.c_void_p(-1).value) else None


def still(pid, on):
    """the program stands still, or goes on"""
    h = ctypes.c_void_p(k32.OpenProcess(0x0800, False, pid))
    getattr(ctypes.windll.ntdll, 'NtSuspendProcess' if on else 'NtResumeProcess')(h)
    k32.CloseHandle(h)


def steps(pc, verb, sec):
    """the steps that are told until the updater ends: (exit code or None, steps)"""
    p, t0, seen = pc.updater(verb, wait=False), time.time(), set()
    while p.poll() is None and time.time() - t0 < sec:
        seen.add(pc.state().get('phase'))
        time.sleep(0.05)
    if p.poll() is None:
        kill(p.pid)
        return None, seen
    pc.engine()
    return p.returncode, seen


@test
def no_temperature(mk):
    """a temperature that is not read is no heat"""
    for what, cfg, first, then in (('only watched, no temperature at all', {'backend': 'none'}, dict(cpu=NO_CPU, gpu=None), {}), ('the CPU temperature is lost', {}, {}, dict(cpu=NO_CPU)), ('no temperature at all', {}, {}, dict(cpu=NO_CPU, gpu={'name': 'Fake GPU', 'temps': {}, 'load': {}}))):
        pc = mk(cfg)
        v = VS.up[0]
        pc.hub.offer(v, VS.files(v))
        pc.set(**first)
        pc.start()
        time.sleep(5)
        pc.set(**then)
        ok(pc.until(lambda: 'sensor loss' in pc.log(), 15) is not None, '%s: the engine says sensor loss' % what)
        pc.mine = pc.settings()
        c, seen = steps(pc, 'now', 60)
        ok(c == 0 and pc.state().get('result') == 'updated' and 'wait' not in seen, '%s: updated, and it never says too hot (%s, %s)' % (what, c, pc.state().get('text')))
        ok('update: a temperature is not read' in pc.log(), '%s: the log says that it goes on without a temperature' % what)
    pc = mk({'backend': 'none'}, {'FANCURVE_TEST_UPDATEMS': FAST})
    pc.hub.offer(v, VS.files(v))
    pc.set(cpu=NO_CPU, gpu=None)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 50) is not None, 'no temperature, by itself: updated when all else is calm')
    pc.engine()


@test
def way_back_at_once(mk):
    """the updater is ended when it has just asked the engine to stop, and the way back runs while that one still stops"""
    for wait in (0.05, 0.4, 1.5):
        pc, v, f = offered(mk)
        p, stop = pc.updater('now', wait=False), os.path.join(pc.dir, 'fan-curve.stop')
        while not os.path.exists(stop) and p.poll() is None:
            time.sleep(0.005)
        kill(p.pid)
        time.sleep(wait)
        rec = open(pc.recovery()).read().strip()
        ok(pc.updater('recover', rec) == 0, 'way back after %.2f s' % wait)
        time.sleep(4)
        pc.is_old('way back after %.2f s' % wait)


@test
def stands_still(mk):
    """a PC that sleeps while the new engine is tried: that time does not count"""
    pc, v, f = offered(mk)
    p = pc.updater('now', wait=False)
    pc.until(lambda: open(pc.exe, 'rb').read() == f[ENGINE] if os.path.exists(pc.exe) else False, 60)
    still(p.pid, True)
    time.sleep(40)
    still(p.pid, False)
    p.wait(100)
    pc.engine()
    ok(p.returncode == 0 and pc.state()['result'] == 'updated', 'the updater stood still for 40 s: updated all the same (%s)' % pc.state().get('text'))
    pc.is_new('it stood still', v, f)


@test
def calm_lost(mk):
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': FAST})
    v, cool = VS.up[0], pc.pc['cpu']
    pc.hub.offer(v, VS.files(v))
    pc.hub.slow = 0.05
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()
    pc.until(lambda: pc.state().get('phase') == 'download', 30)
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 78}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}})
    pc.until(lambda: 'phase' in pc.state() and not pc.state()['phase'], 50)
    ok(pc.files() == pc.old and not pc.state().get('looked'), 'warm again after the download: nothing is installed, and this look does not count for a day')
    pc.hub.slow = 0
    pc.set(cpu=cool)
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 50) is not None, 'calm again: installed at the next try, not a day later')
    pc.engine()


@test
def slow_rounds(mk):
    """an engine that looks at the temperatures every 30 or 90 s only"""
    a, v, f = auto(mk, cfg={'intervalSec': 30})
    b, _, _ = offered(mk, cfg={'intervalSec': 90})
    time.sleep(3)
    t0 = time.time()
    p = b.updater('now', wait=False)
    ok(b.until(lambda: b.state().get('phase') == 'install', 25) is not None, 'every 90 s, by hand: the engine answers at once (%.1f s)' % (time.time() - t0))
    ok(a.until(lambda: a.state().get('result') == 'updated', 240) is not None, 'every 30 s, by itself: updated after %.0f s' % (time.time() - t0))
    ok(b.until(lambda: p.poll() is not None, 340) is not None and p.returncode == 0 and b.state()['result'] == 'updated', 'every 90 s, by hand: updated after %.0f s' % (time.time() - t0))
    ok(time.time() - t0 > 180, 'every 90 s: seen over several rounds')
    a.engine()
    b.engine()
    a.is_new('every 30 s', v, f)
    b.is_new('every 90 s', v, f)


@test
def held_files(mk):
    """another program holds a file: that is not the fault of the version"""
    pc, v, f = offered(mk)
    h = hold(os.path.join(pc.home, 'README.md'))
    c, s = pc.updater('now'), pc.state()
    ok(h and c == 1 and s['result'] == 'undone' and 'did not work here' not in s['text'] and 'README.md cannot be replaced' in s['text'], 'a held file: the old version is back, and it says why (%s)' % s.get('text'))
    pc.is_old('a held file')
    ok(v not in pc.book()['bad'], 'a held file: the version is not a bad one')
    k32.CloseHandle(h)
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'let go: updated')
    # a new engine that is bad, and its file is held, so that the old one cannot come back yet
    pc, v, f = offered(mk, 'ends')
    p, h = pc.updater('now', wait=False), None
    while h is None and p.poll() is None:
        try:
            if open(pc.exe, 'rb').read() == f[ENGINE]:
                h = hold(pc.exe)
        except OSError:
            pass
    p.wait(150)
    s = pc.state()
    ok(h and p.returncode == 1 and 'cannot be put back yet' in s['text'] and 'the board runs the fans' in s['text'] and pc.ctl() == Pc.AUTO, 'a bad engine that is held: says so, the board has the fans (%s)' % s.get('text'))
    rec = open(pc.recovery()).read().strip()
    for i in range(7):
        pc.updater('recover' if i != 3 else 'now', rec)
        if not (pc.book().get('open') and os.path.exists(pc.recovery()) and pc.state()['result'] == 'undone'):
            break
    ok(i == 6 and pc.state()['result'] == 'undone', 'still held: tried again and again, never "updated" (%d, %s)' % (i, pc.state().get('text')))
    ok(pc.log().count('is taken out again') == 1, 'still held: one line in the log, not one a minute')
    k32.CloseHandle(h)
    ok(pc.updater('recover', rec) == 0 and pc.state()['text'].endswith('so %s is back.' % VS.old), 'let go: %s' % pc.state().get('text'))
    pc.is_old('let go')
    ok(v in pc.book()['bad'], 'let go: the version is still a bad one')


@test
def frozen_engine(mk):
    """the old engine and its watcher both stand still: nobody can hand the fans back, and that is what it says"""
    pc, v, f = offered(mk)
    for x in (pc.loop(), pc.p.pid):
        still(x, True)
    c, s = pc.updater('now'), pc.state()
    ok(c == 1 and 'could not be handed back' in s['text'] and 'the board runs the fans' not in s['text'], 'a frozen engine: "%s"' % s.get('text'))
    ok(v not in pc.book()['bad'] and pc.files() == pc.old, 'a frozen engine: the version is not a bad one, the files are the old ones')


@test
def refused_once(mk):
    """by itself a release that is not right is fetched once, not every day"""
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': FAST})
    v = VS.up[0]
    f = VS.files(v)
    pc.hub.offer(v, f, digest='0' * 64)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()

    def next_day():
        n = pc.hub.asked.count('/releases')
        s = pc.state()
        s['looked'] = '2026-01-01T00:00:00'
        json.dump(s, open(os.path.join(pc.home, 'update', 'state.json'), 'w'))
        return pc.until(lambda: pc.hub.asked.count('/releases') > n and pc.state().get('looked', '') > '2026-01-02' and not pc.state().get('phase'), 30)
    ok(pc.until(lambda: pc.state().get('result') == 'failed', 40) is not None, 'by itself, a wrong hash: refused')
    ok(next_day() is not None and next_day() is not None, 'two days later: it looked twice more')
    n = [a for a in pc.hub.asked if 'download' in a]
    ok(len(n) == 1 and 'SHA-256' in pc.state()['text'], 'fetched once (%d), and the card still says why' % len(n))
    pc.hub.list.clear()
    pc.hub.offer(v, f)
    next_day()
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 40) is not None, 'the file was put right on GitHub: installed')
    pc.engine()


@test
def scanner_holds_the_new_program(mk):
    """a virus scanner does not let the downloaded program start: not the fault of the release, it is tried again"""
    pc = mk(None, {'FANCURVE_TEST_UPDATEMS': FAST})
    v = VS.up[0]
    f = VS.files(v)
    pc.hub.offer(v, f)
    open(os.path.join(pc.dir, 'fan-control.json'), 'w').write('{"autoUpdate":true}')
    pc.start()
    pc.driven()
    new, h, t = os.path.join(pc.home, 'update', 'new'), [], time.time()
    while not h and time.time() - t < 40:
        # the second program is under way, so the first one is written
        if os.path.exists(os.path.join(new, APP)):
            x = hold(os.path.join(new, ENGINE), 0)
            h = [x] if x else []
        time.sleep(0.002)
    ok(h, 'a scanner holds the new program')
    ok(pc.until(lambda: pc.state().get('result') == 'failed', 40) is not None and 'could not be started' in pc.state()['text'] and 'try again later' in pc.state()['text'], 'held: says so (%s)' % pc.state().get('text'))
    ok(not pc.book().get('refused') and pc.files() == pc.old and pc.soft(), 'held: the release is not a refused one, nothing was touched')
    if not h:
        return
    k32.CloseHandle(h[0])
    s = pc.state()
    s['looked'] = '2026-01-01T00:00:00'
    json.dump(s, open(os.path.join(pc.home, 'update', 'state.json'), 'w'))
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 60) is not None, 'let go, the next day: installed by itself')
    pc.engine()


@test
def record_held_at_the_end(mk):
    """the update's own record cannot be written any more: the old version is back whole, and the task closes the record later"""
    pc, v, f = offered(mk)
    p, h = pc.updater('now', wait=False), None
    while h is None and p.poll() is None:
        if pc.book().get('open') and os.path.exists(pc.recovery()):
            h = hold(os.path.join(pc.home, 'update', 'journal.json'))
        time.sleep(0.01)
    p.wait(200)
    ok(h and p.returncode == 1 and pc.state()['result'] == 'undone' and pc.files() == pc.old, 'a held record: every program file is the old one again, none of the new version stays (%s)' % sorted(set(pc.files()) - set(pc.old)))
    ok(pc.book().get('open') and os.path.exists(pc.recovery()), 'a held record: it is still open, so the task that looks after it stays')
    k32.CloseHandle(h)
    rec = pc.recovery()
    ok(pc.updater('recover', open(rec).read().strip() if os.path.exists(rec) else None) == 0, 'let go: the task closes it')
    pc.is_old('a held record')


@test
def work_and_recording(mk):
    busy = {'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 55}, 'power': {'Package': 60}, 'load': {'CPU Total': 90}}
    pc, v, f = auto(mk, env={'FANCURVE_TEST_UPDATEMS': '1500,4000,86400000,1000'})
    cool = pc.pc['cpu']
    pc.set(cpu=busy)
    time.sleep(12)
    ok(not pc.hub.asked, 'the CPU works hard and is cool: by itself it waits')
    pc.set(cpu=cool)
    ok(pc.until(lambda: pc.state().get('result') == 'updated', 60) is not None, 'the work is done: it goes on')
    pc.engine()
    pc, v, f = auto(mk, env={'FANCURVE_TEST_RECORDING': '1'})
    time.sleep(8)
    ok('a calm moment' in pc.log() and not pc.hub.asked and pc.files() == pc.old, 'something is recorded: by itself it waits')
    pc.set(cpu=busy)
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'Update now waits for neither (%s)' % pc.state().get('text'))


@test
def settings_far_above(mk):
    """fan-curve.json five folders above the programs: the kept copy, two folders deeper, finds it too"""
    pc = mk(home='a/b/c/d/Program Files (x86)')
    v = VS.up[0]
    pc.hub.offer(v, VS.files(v))
    pc.start()
    ok(pc.driven() is not None, 'far above: the installed version drives the fans')
    ok(pc.updater('now', FANCURVE_TEST_CUT='engine') == 77, 'far above: cut in the middle')
    ok(pc.updater('recover', open(pc.recovery()).read().strip()) == 0, 'far above: put right by the kept copy')
    pc.is_old('far above')
    ok('is taken out again' in pc.log(), 'far above: the log is the one beside the settings')


@test
def other_pcs(mk):
    # a ThinkPad
    t = Think(mk)
    pc, v = t.pc, VS.up[0]
    f = VS.files(v)
    pc.hub.offer(v, f)
    pc.start()
    ok(t.driven() is not None, 'thinkpad: the installed version drives the fan')
    lv = ('01', '02', '03', '04', '05', '06', '07')
    pc.watch(lambda: t.reg() in lv)
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'thinkpad: updated (%s, %.1f s with the firmware)' % (pc.state().get('text'), pc.gap()))
    pc.is_new('thinkpad', v, f, lambda: t.reg() in lv)
    t.clean('thinkpad')
    # a Razer laptop
    b = Blade(mk)
    pc = b.pc
    pc.hub.offer(v, f)
    pc.start()
    ok(b.driven() is not None, 'razer: the installed version drives the fans')
    pc.watch(lambda: b.rpm() > 0)
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'razer: updated (%s, %.1f s in auto)' % (pc.state().get('text'), pc.gap()))
    ok(pc.files() == dict(pc.old, **{n.replace('\\', '/'): x for n, x in f.items()}) and pc.settings() == pc.mine and b.driven() is not None, 'razer: the new version drives them, the settings the same')
    # only watched: there is no fan to drive
    pc = mk({'backend': 'none'})
    pc.hub.offer(v, f)
    pc.start()
    pc.until(lambda: os.path.exists(os.path.join(pc.dir, 'fan-auto.json')), 15)
    time.sleep(3)
    pc.mine = pc.settings()
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated', 'monitor only: updated (%s)' % pc.state().get('text'))
    pc.is_new('monitor only', v, f, lambda: True)
    ok(pc.ctl() == Pc.AUTO, 'monitor only: no fan written')
    # the fan task is off: it stays off
    pc = mk()
    pc.hub.offer(v, f)
    pc.mine = pc.settings()
    ok(pc.updater('now') == 0 and pc.state()['result'] == 'updated' and 'was not tried' in pc.state()['text'], 'fan control off: updated, and it says that it was not tried (%s)' % pc.state().get('text'))
    pc.is_new_off = pc.files() == dict(pc.old, **{n.replace('\\', '/'): x for n, x in f.items()})
    ok(pc.is_new_off and pc.engine() is None and pc.settings() == pc.mine and not os.path.exists(pc.recovery()), 'fan control off: it stays off')


@test
def two_at_once(mk):
    pc, v, f = offered(mk)
    pc.hub.slow = 0.05
    a = pc.updater('now', wait=False)
    pc.until(lambda: pc.state().get('phase') == 'download', 10)
    ok(pc.updater('now') == 6 and pc.updater('recover') == 6, 'a second update at the same time: ends with 6')
    a.wait(90)
    ok(a.returncode == 0 and pc.state()['result'] == 'updated', 'and the first goes on (%s)' % pc.state().get('text'))
    pc.engine()
    pc.is_new('two at once', v, f)


@test
def window_comes_back(mk):
    """the tray on a hidden desktop: after an update the new program takes its place by itself, with the window on About"""
    import rust_app as A
    pc, v, f = offered(mk)
    # a thread sees the windows of its own desktop only
    x = threading.Thread(target=on_hidden_desktop, args=(A, pc, v, f))
    x.start()
    x.join()


def on_hidden_desktop(A, pc, v, f):
    A.u32.CreateDesktopW.restype = ctypes.c_void_p
    desk = 'fancurve-upd-%d' % os.getpid()
    h = ctypes.c_void_p(A.u32.CreateDesktopW(desk, None, None, 0, 0x10000000, None))
    if not ok(h and A.u32.SetThreadDesktop(h), 'a hidden desktop'):
        return
    a = A.App.__new__(A.App)
    a.exe, a.desk, a.dir, a.cfg = pc.app, desk, pc.dir, pc.cfg
    a.id, a.pids, a.env = pc.env['FANCURVE_TEST_APP'], set(), pc.env
    a.pid = a.start('--tray')
    pc.pids.add(a.pid)
    ok(a.until(a.tray) and a.open(), 'the old tray and its window are there')
    first, w = a.pid, a.child()
    pc.pids.add(w)
    ok(pc.updater('now') == 0, 'updated')

    def new():
        for p in F.snapshot():
            if p[2] == APP and p[0] not in OWN and own(p[0], exe=pc.app):
                pc.pids.add(p[0])
        return [p for p in pc.pids if p not in (first, w) and running(p) and [1 for _, t in a.windows(p) if t == 'Fan curve tray']]
    ok(a.until(new, 40), 'the new tray is there by itself')
    a.pid = (new() or [None])[0]
    ok(a.until(lambda: not running(first) and not running(w), 25), 'the old one and its window are gone')
    ok(a.pid and a.until(a.win, 25), 'and the window is open again')
    ok(pc.files()[APP] == f[APP], 'it is the new program')
    if SHOTS and a.pid and a.win():
        time.sleep(3)
        a.picture(os.path.join(SHOTS, 'live-after-update.png'))
    new()
    if a.pid:
        pc.pids.update(children(a.pid, pc.app))
    a.do(A.EXIT)
    ok(a.until(lambda: not running(a.pid), 15), 'Exit ends it')
    import winreg
    for k in ('Software\\FanCurveAppTest\\' + a.id, r'Software\FanCurveAppTest'):
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, k)
        except OSError:
            pass


def main():
    global VS, SHOTS
    ap = argparse.ArgumentParser()
    ap.add_argument('--dir', required=True)
    ap.add_argument('--newer', nargs=2, required=True)
    ap.add_argument('--only', default='')
    ap.add_argument('--shots', default='')
    a = ap.parse_args()
    SHOTS = a.shots
    work = tempfile.mkdtemp(prefix='fancurve-versions-')
    VS = Versions(a.dir, a.newer, work)
    try:
        for t in [t for t in tests if re.search(a.only, t.__name__)]:
            pcs, t0 = [], time.time()

            def mk(cfg=None, env=None, **k):
                pcs.append(Upd(VS, cfg, env, **k))
                return pcs[-1]
            was = F.bad
            try:
                t(mk)
            except Exception as e:
                import traceback
                traceback.print_exc()
                ok(False, '%s: %r' % (t.__name__, e))
            for p in pcs:
                if F.bad > was and os.path.isdir(p.dir):
                    print('     log: ' + ' | '.join(l[11:200] for l in p.log().splitlines() if 'update' in l or 'error' in l)[-1500:])
                    print('     state: %s' % p.state())
                p.end()
                if p.until(lambda: not p.left(), 5) is None:
                    ok(False, '%s: a process is left' % t.__name__)
            for x in F.red:
                print('FAIL ' + x)
            F.red.clear()
            print('     %s: %.0f s' % (t.__name__, time.time() - t0), flush=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print('%d failed' % F.bad)
    return 1 if F.bad else 0


if __name__ == '__main__':
    sys.exit(main())
