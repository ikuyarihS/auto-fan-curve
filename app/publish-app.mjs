// Builds (dotnet build) and publishes the app to app/publish/FanCurveApp.exe, framework-dependent (.NET Desktop runtime).
// node app/publish-app.mjs            build + publish now
// import { ensurePublished } ...      used by the checks: one build at a time (lock folder), skipped when publish is newer than the sources
// import { ensureBuilt } ...          test build only: dotnet build into <repo>-test-build next to the repo folder (env
//                                     FANCURVE_TEST_BUILD_DIR overrides; never inside the repo tree, never app/publish, never
//                                     the running FanCurveApp.exe); same lock, skipped when that build is newer than the sources
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, renameSync, rmSync, statSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = dirname(fileURLToPath(import.meta.url));
export const exe = join(app, "publish", "FanCurveApp.exe");
const dll = join(app, "publish", "FanCurveApp.dll");
const lock = join(app, "obj", "publish.lock");
const env = { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1", DOTNET_SKIP_FIRST_TIME_EXPERIENCE: "1" };
const sleep = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
const run = (args) => spawnSync("dotnet", args, { cwd: app, encoding: "utf8", windowsHide: true, env });
const errors = (s) => s.split(/\r?\n/).filter((l) => /error/i.test(l)).slice(0, 25).join("\n") || s.slice(-3000);

// the test build sits OUTSIDE the repo tree: third-party dlls it copies (WinRT.Runtime.dll) are not repo files and must
// not be scanned or staged as such
const repoRoot = resolve(app, "..");
export const testDir = process.env.FANCURVE_TEST_BUILD_DIR
  ? resolve(process.env.FANCURVE_TEST_BUILD_DIR)
  : join(dirname(repoRoot), basename(repoRoot) + "-test-build");
export const testExe = join(testDir, "FanCurveApp.exe");
// an older test build lived in app/obj/test-build: moved out of the tree once (moved, never deleted)
const legacyTestDir = join(app, "obj", "test-build");
export function moveLegacyTestBuild() {
  if (!existsSync(legacyTestDir)) return;
  const to = existsSync(testDir) ? testDir + "-old-" + Date.now() : testDir;
  try { mkdirSync(dirname(to), { recursive: true }); renameSync(legacyTestDir, to); } catch {}
}

// every source the build reads: *.cs, *.csproj, *.ico, *.manifest, *.xaml, *.resx in app/ and its subfolders (new code
// such as the location and ambient parts may sit in a subfolder), never the build output (obj, bin, publish)
const SKIP = new Set(["obj", "bin", "publish", "node_modules", ".vs"]);
export function sourceFiles(dir = app) {
  const out = [];
  for (const d of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, d.name);
    if (d.isDirectory()) { if (!SKIP.has(d.name.toLowerCase())) out.push(...sourceFiles(p)); }
    else if (/\.(cs|csproj|ico|manifest|xaml|resx)$/i.test(d.name)) out.push(p);
  }
  return out;
}

export function stale(e = exe, d = dll, root = app) {
  if (!existsSync(e) || !existsSync(d)) return true;
  const built = statSync(d).mtimeMs;
  // app.ico is embedded in the exe: a redrawn icon republishes too
  return sourceFiles(root).some((f) => statSync(f).mtimeMs > built);
}

function takeLock() {
  mkdirSync(join(app, "obj"), { recursive: true });
  for (;;) {
    try { mkdirSync(lock); break; } catch {
      try { if (Date.now() - statSync(lock).mtimeMs > 15 * 60 * 1000) rmSync(lock, { recursive: true, force: true }); } catch {}
      sleep(500);
    }
  }
}

// test build for --smoke / --render checks: dotnet build only, output in testDir; app/publish is never written
// -> { code: 0 ok | 1 build failed | 2 not measurable (no dotnet), msg, exe }
export function ensureBuilt({ force = false } = {}) {
  takeLock();
  try {
    moveLegacyTestBuild();
    if (!force && !stale(testExe, join(testDir, "FanCurveApp.dll"))) return { code: 0, msg: "up to date", exe: testExe };
    const v = run(["--version"]);
    if (v.error || v.status !== 0) return { code: 2, msg: "dotnet not runnable: " + (v.error?.message || v.stderr), exe: testExe };
    const b = run(["build", "FanCurveApp.csproj", "-c", "Release", "-o", testDir, "-nologo", "-p:NuGetAudit=false"]);
    if (b.status !== 0) return { code: 1, msg: "dotnet build failed\n" + errors(b.stdout + b.stderr), exe: testExe };
    if (!existsSync(testExe)) return { code: 1, msg: "no " + testExe, exe: testExe };
    return { code: 0, msg: "built " + testExe + " (0 errors)", exe: testExe };
  } finally { rmSync(lock, { recursive: true, force: true }); }
}

// -> { code: 0 ok | 1 build or publish failed | 2 not measurable (no dotnet, exe locked by a running copy), msg }
export function ensurePublished({ force = false } = {}) {
  takeLock();
  try {
    if (!force && !stale()) return { code: 0, msg: "up to date" };
    const v = run(["--version"]);
    if (v.error || v.status !== 0) return { code: 2, msg: "dotnet not runnable: " + (v.error?.message || v.stderr) };
    const b = run(["build", "FanCurveApp.csproj", "-c", "Release", "-nologo", "-p:NuGetAudit=false"]);
    if (b.status !== 0) return { code: 1, msg: "dotnet build failed\n" + errors(b.stdout + b.stderr) };
    const p = run(["publish", "FanCurveApp.csproj", "-c", "Release", "-o", "publish", "-nologo", "-p:NuGetAudit=false"]);
    if (p.status !== 0) {
      const out = p.stdout + p.stderr;
      if (/being used by another process|MSB3027|MSB3021/.test(out)) return { code: 2, msg: "publish blocked: FanCurveApp.exe is running" };
      return { code: 1, msg: "dotnet publish failed\n" + errors(out) };
    }
    if (!existsSync(exe)) return { code: 1, msg: "no " + exe };
    return { code: 0, msg: "built and published " + exe };
  } finally { rmSync(lock, { recursive: true, force: true }); }
}

if (process.argv[1] && fileURLToPath(import.meta.url).toLowerCase() === process.argv[1].replace(/\//g, "\\").toLowerCase()) {
  const r = ensurePublished({ force: true });
  console.log(r.msg);
  process.exit(r.code);
}
