// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * What the end-to-end tests (`pnpm test:e2e`, `just e2e`) run against, set up
 * by wdio.conf.ts before the specs and torn down after them:
 *
 * 1. Checks that nothing would get in the way: `\\.\pipe\keitora` must be
 *    free (no installed service, no other `keitora-service --console`), no
 *    Keitora app may run (it is single-instance), and the WebDriver ports
 *    must be free.
 * 2. Builds the app with `tauri build --debug --no-bundle`, which embeds
 *    `dist/` and keeps debug assertions, so the app trusts a pipe served by
 *    the current user (ADR-0021), and `keitora-service`, whose `--console`
 *    exists only with debug assertions.
 * 3. Gets the msedgedriver of the installed WebView2's exact version from
 *    Microsoft's download host, once, and checks its Microsoft signature.
 * 4. Starts `keitora-service --console --data-dir <fresh temporary folder>`,
 *    with browsers renamed so that none of the developer's is ended
 *    ({@link serviceEnv}), and `tauri-driver`, which starts msedgedriver, which starts the app.
 *
 * {@link E2eEnvironment.stop} stops only the processes it started and
 * deletes the temporary folder.
 */

import {
  type ChildProcess,
  execFileSync,
  spawn,
  type SpawnOptions,
} from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The repository's root folder. */
const REPO_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);

/** apps/desktop, where the Tauri CLI runs. */
const DESKTOP_DIR = path.join(REPO_ROOT, "apps", "desktop");

/** Cargo's output folder, the workspace's unless `CARGO_TARGET_DIR` moves it. */
const TARGET_DIR = process.env.CARGO_TARGET_DIR
  ? path.resolve(process.env.CARGO_TARGET_DIR)
  : path.join(REPO_ROOT, "target");

/** The app built by `tauri build --debug`, which the capability points at. */
export const DESKTOP_EXE = path.join(
  TARGET_DIR,
  "debug",
  "keitora-desktop.exe",
);

/** The service built by `cargo build`. */
const SERVICE_EXE = path.join(TARGET_DIR, "debug", "keitora-service.exe");

/** The port of `tauri-driver`, which WebdriverIO talks to (its default). */
export const DRIVER_PORT = 4444;

/** The port of msedgedriver, which `tauri-driver` talks to (its default). */
const NATIVE_DRIVER_PORT = 4445;

/** The pipe the service serves, `\\.\pipe\keitora`, as `\\.\pipe\` lists it. */
const PIPE_NAME = "keitora";

/** The folder that lists the named pipes. */
const PIPE_FOLDER = "\\\\.\\pipe\\";

/** The image name of the app's process. */
const DESKTOP_IMAGE = "keitora-desktop.exe";

/** The `tauri-driver` version CI installs and CONTRIBUTING.md asks for. */
const TAURI_DRIVER_VERSION = "2.2.0";

/** The registry keys where the WebView2 runtime records its version (`pv`). */
const WEBVIEW2_KEYS = [
  String.raw`HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`,
  String.raw`HKLM\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`,
  String.raw`HKCU\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`,
];

/** How long a started process gets to become ready, or to stop. */
const WAIT_MS = 30_000;

/** The file of the temporary folder that the service's standard error goes to. */
const SERVICE_LOG = "service-stderr.log";

/** Windows' own tools, by full path, so that no copy on PATH runs instead. */
const SYSTEM32 = path.join(
  process.env.SystemRoot ?? String.raw`C:\Windows`,
  "System32",
);

// --- Pure helpers (unit-tested in harness.spec.ts) ---------------------------

/**
 * The WebView2 version in the output of `reg query <key> /v pv`, or
 * `undefined` if it has none. Only a four-part version is accepted, since it
 * becomes part of a URL and of a folder name.
 */
export function parseRegistryVersion(output: string): string | undefined {
  const match = /^\s*pv\s+REG_SZ\s+(\d+\.\d+\.\d+\.\d+)\s*$/m.exec(output);
  return match?.[1];
}

/** Where Microsoft publishes the msedgedriver of `version` for 64-bit Windows. */
export function edgeDriverUrl(version: string): string {
  return `https://msedgedriver.microsoft.com/${version}/edgedriver_win64.zip`;
}

/** Whether `tasklist /fo csv /nh` output lists the app's process. */
export function listsDesktopApp(tasklistCsv: string): boolean {
  return tasklistCsv
    .split(/\r?\n/)
    .some((line) => line.toLowerCase().startsWith(`"${DESKTOP_IMAGE}"`));
}

/** The prefix of the development settings a debug service reads. */
const DEV_ENV_PREFIX = "KEITORA_DEV_";

/**
 * The environment of the console service: the caller's, without any of its
 * own `KEITORA_DEV_…` settings, and with browser executables renamed to
 * `zq-e2e-<pid>-chrome.exe` and `zq-e2e-<pid>-msedge.exe`. Since T-4.6 a
 * session that blocks a site ends Chrome and Edge without an active
 * extension; no real program has such a name, so the developer's own
 * browsers are never ended.
 */
export function serviceEnv(
  inherited: NodeJS.ProcessEnv,
  pid: number,
): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {};
  for (const [name, value] of Object.entries(inherited)) {
    // Windows names are case-insensitive, so compare them in upper case.
    if (!name.toUpperCase().startsWith(DEV_ENV_PREFIX)) env[name] = value;
  }
  env.KEITORA_DEV_BROWSER_EXE_PREFIX = `zq-e2e-${pid}-`;
  return env;
}

/** Whether a listing of `\\.\pipe\` has the service's pipe. */
export function listsServicePipe(pipes: readonly string[]): boolean {
  return pipes.some((name) => name.toLowerCase() === PIPE_NAME);
}

// --- Preconditions -----------------------------------------------------------

function pipeIsServed(): boolean {
  return listsServicePipe(fs.readdirSync(PIPE_FOLDER));
}

function desktopAppRuns(): boolean {
  const output = execFileSync(
    path.join(SYSTEM32, "tasklist.exe"),
    ["/fi", `IMAGENAME eq ${DESKTOP_IMAGE}`, "/fo", "csv", "/nh"],
    { encoding: "utf8" },
  );
  return listsDesktopApp(output);
}

/** Resolves once a test server could listen on `port`, then closes it. */
function assertPortFree(port: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", () =>
      reject(
        new Error(
          `Port ${port} is in use: stop any tauri-driver or msedgedriver still running.`,
        ),
      ),
    );
    server.listen(port, "127.0.0.1", () => server.close(() => resolve()));
  });
}

async function assertNothingInTheWay(): Promise<void> {
  if (pipeIsServed()) {
    throw new Error(
      String.raw`\\.\pipe\keitora is already served: stop the installed Keitora service ` +
        "or any `keitora-service --console` before running the end-to-end tests.",
    );
  }
  if (desktopAppRuns()) {
    throw new Error(
      "A Keitora app is running: quit it (tray icon > Quit) before running the " +
        "end-to-end tests. The app is single-instance, so the tests' app would exit.",
    );
  }
  await assertPortFree(DRIVER_PORT);
  await assertPortFree(NATIVE_DRIVER_PORT);
}

// --- Builds ------------------------------------------------------------------

/** Runs a build step in the foreground, its output shown; throws if it fails. */
function run(command: string, args: string[], cwd: string): void {
  console.log(`[e2e] ${command} ${args.join(" ")}`);
  execFileSync(command, args, { cwd, stdio: "inherit" });
}

function build(): void {
  run(
    process.execPath,
    [
      path.join(DESKTOP_DIR, "node_modules", "@tauri-apps", "cli", "tauri.js"),
      "build",
      "--debug",
      "--no-bundle",
      "--",
      "--locked",
    ],
    DESKTOP_DIR,
  );
  run("cargo", ["build", "--locked", "-p", "keitora-service"], REPO_ROOT);
}

// --- msedgedriver ------------------------------------------------------------

function webView2Version(): string {
  for (const key of WEBVIEW2_KEYS) {
    let output: string;
    try {
      output = execFileSync(
        path.join(SYSTEM32, "reg.exe"),
        ["query", key, "/v", "pv"],
        {
          encoding: "utf8",
          stdio: ["ignore", "pipe", "ignore"],
        },
      );
    } catch {
      continue;
    }
    const version = parseRegistryVersion(output);
    if (version !== undefined && version !== "0.0.0.0") return version;
  }
  throw new Error(
    "The WebView2 runtime is not installed (no version in the registry).",
  );
}

/**
 * Fails unless `exe` has a valid Authenticode signature from Microsoft.
 * Windows PowerShell gets no `PSModulePath`, so that one set by PowerShell 7
 * (as on CI) can't keep it from loading its own modules.
 */
function assertSignedByMicrosoft(exe: string): void {
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    KEITORA_E2E_SIGNED_FILE: exe,
  };
  delete env.PSModulePath;
  const output = execFileSync(
    path.join(SYSTEM32, "WindowsPowerShell", "v1.0", "powershell.exe"),
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      "$s = Get-AuthenticodeSignature -LiteralPath $env:KEITORA_E2E_SIGNED_FILE; " +
        "Write-Output $s.Status; Write-Output $s.SignerCertificate.Subject",
    ],
    { encoding: "utf8", env },
  );
  const [status, subject = ""] = output.trim().split(/\r?\n/);
  if (
    status?.trim() !== "Valid" ||
    !/(^|, )O=Microsoft Corporation(,|$)/.test(subject)
  ) {
    throw new Error(`${exe} is not signed by Microsoft (${output.trim()}).`);
  }
}

/**
 * The msedgedriver that matches the installed WebView2, downloaded into
 * `target/e2e/msedgedriver/<version>/` the first time.
 */
async function edgeDriver(): Promise<string> {
  const version = webView2Version();
  const folder = path.join(TARGET_DIR, "e2e", "msedgedriver", version);
  const exe = path.join(folder, "msedgedriver.exe");
  if (!fs.existsSync(exe)) {
    const url = edgeDriverUrl(version);
    console.log(`[e2e] downloading ${url}`);
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(
        `No msedgedriver for WebView2 ${version} at ${url} (HTTP ${response.status}).`,
      );
    }
    // A fresh folder per download, renamed into place only once complete
    // and checked, so that a failed download leaves nothing behind.
    const partial = fs.mkdtempSync(
      path.join(os.tmpdir(), "keitora-msedgedriver-"),
    );
    try {
      const zip = path.join(partial, "edgedriver_win64.zip");
      fs.writeFileSync(zip, Buffer.from(await response.arrayBuffer()));
      execFileSync(path.join(SYSTEM32, "tar.exe"), ["-xf", zip, "-C", partial]);
      assertSignedByMicrosoft(path.join(partial, "msedgedriver.exe"));
      fs.mkdirSync(folder, { recursive: true });
      fs.copyFileSync(path.join(partial, "msedgedriver.exe"), exe);
    } finally {
      fs.rmSync(partial, { recursive: true, force: true });
    }
  }
  assertSignedByMicrosoft(exe);
  return exe;
}

// --- Processes ---------------------------------------------------------------

/** Why a process couldn't start (`spawn`'s `error` event), by process. */
const startErrors = new WeakMap<ChildProcess, Error>();

/** `spawn`, remembering a failure to start instead of throwing it later. */
function start(
  command: string,
  args: string[],
  options: SpawnOptions,
): ChildProcess {
  const child = spawn(command, args, { ...options, windowsHide: true });
  child.once("error", (error) => startErrors.set(child, error));
  return child;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Waits for `ready()`, failing early if `child` exits first. */
async function waitUntil(
  what: string,
  child: ChildProcess,
  ready: () => boolean | Promise<boolean>,
  details: () => string = () => "",
): Promise<void> {
  const deadline = Date.now() + WAIT_MS;
  while (!(await ready())) {
    const error = startErrors.get(child);
    if (error !== undefined) {
      throw new Error(`${what} didn't start: ${error.message}`);
    }
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(
        `${what} exited (${child.exitCode ?? child.signalCode}).${details()}`,
      );
    }
    if (Date.now() > deadline) {
      throw new Error(`${what} wasn't ready within ${WAIT_MS} ms.`);
    }
    await sleep(100);
  }
}

/** Whether something accepts connections on `port`. */
function accepts(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = net.connect(port, "127.0.0.1");
    socket.once("connect", () => {
      socket.destroy();
      resolve(true);
    });
    socket.once("error", () => resolve(false));
  });
}

/** Resolves when `child` has exited, or after `ms` with `false`. */
function exited(child: ChildProcess, ms: number): Promise<boolean> {
  if (child.exitCode !== null || child.signalCode !== null)
    return Promise.resolve(true);
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), ms);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve(true);
    });
  });
}

/** Ends `child` and every process it started that still runs (`/t`). */
function killTree(child: ChildProcess): void {
  if (child.pid === undefined || child.exitCode !== null) return;
  try {
    execFileSync(
      path.join(SYSTEM32, "taskkill.exe"),
      ["/pid", String(child.pid), "/t", "/f"],
      {
        stdio: "ignore",
      },
    );
  } catch {
    // Already gone.
  }
}

/** The app's WebView2 data, in Tauri's local data folder for its identifier. */
const WEBVIEW_DATA = path.join(
  process.env.LOCALAPPDATA ?? os.homedir(),
  "io.github.corneliodev.keitora",
  "EBWebView",
);

/** How long {@link diagnoseAppStart} lets the app run. */
const DIAGNOSIS_MS = 15_000;

/** The paths of the `DevToolsActivePort` files below `folder`, if any. */
function devToolsPortFiles(folder: string): string[] {
  if (!fs.existsSync(folder)) return [];
  return fs
    .readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((name) => path.basename(name) === "DevToolsActivePort")
    .map((name) => path.join(folder, name));
}

/** `tasklist /v` rows (CSV) of the processes that match `filter`. */
function tasks(filter: string): string {
  try {
    return execFileSync(
      path.join(SYSTEM32, "tasklist.exe"),
      ["/v", "/fo", "csv", "/nh", "/fi", filter],
      { encoding: "utf8" },
    ).trim();
  } catch (error) {
    return `(tasklist failed: ${String(error)})`;
  }
}

/** What a Windows PowerShell command prints, or why it couldn't run. */
function powershell(command: string): string {
  const env: NodeJS.ProcessEnv = { ...process.env };
  delete env.PSModulePath;
  try {
    return execFileSync(
      path.join(SYSTEM32, "WindowsPowerShell", "v1.0", "powershell.exe"),
      ["-NoProfile", "-NonInteractive", "-Command", `${command}; exit 0`],
      { encoding: "utf8", env },
    ).trim();
  } catch (error) {
    return `(PowerShell failed: ${String(error)})`;
  }
}

/** The command lines of WebView2's browser processes (not its children). */
function webView2BrowserCommandLines(): string {
  return powershell(
    "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | " +
      "Where-Object { $_.CommandLine -notmatch '--type=' } | " +
      "ForEach-Object { [string]$_.ProcessId + ' ' + $_.CommandLine }",
  );
}

/** Edge and WebView2 policies, and WebView2 settings in the environment. */
function webView2Settings(): string {
  return powershell(
    "foreach ($k in 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge','HKCU:\\SOFTWARE\\Policies\\Microsoft\\Edge','HKLM:\\SOFTWARE\\WOW6432Node\\Policies\\Microsoft\\Edge') " +
      "{ if (Test-Path $k) { Get-ChildItem $k -Recurse | ForEach-Object { $_.Name; $_.Property | ForEach-Object { '  ' + $_ } }; " +
      "'(' + $k + ')'; (Get-ItemProperty $k | Out-String).Trim() } }; " +
      "Get-ChildItem Env: | Where-Object { $_.Name -match 'WEBVIEW2' } | ForEach-Object { $_.Name + '=' + $_.Value }; " +
      "'Elevated: ' + [string]([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)",
  );
}

/** The files below `folder`, two levels deep, one per line. */
function listing(folder: string): string {
  if (!fs.existsSync(folder)) return `(${folder} doesn't exist)`;
  return fs
    .readdirSync(folder, { recursive: true, encoding: "utf8" })
    .filter((name) => name.split(path.sep).length <= 2)
    .join("\n");
}

/** The first `count` warnings and errors of a Chromium log, then its last lines. */
function chromiumLogSummary(file: string, count: number): string {
  if (!fs.existsSync(file)) return `(no ${file})`;
  const lines = fs.readFileSync(file, "utf8").split(/\r?\n/);
  const problems = lines.filter((line) => /:(WARNING|ERROR|FATAL):/.test(line));
  return [...problems.slice(0, count), "...", ...lines.slice(-count)].join(
    "\n",
  );
}

/**
 * After a failed run, starts the app on its own for a few seconds, with the
 * environment msedgedriver gives it plus WebView2's own logging, and prints
 * what it wrote, whether it still ran, whether WebView2 opened its DevTools
 * port (what msedgedriver waits for), the WebView2 processes and the
 * session they run in, and WebView2's log. msedgedriver starts the app
 * without showing its output, so this is how to tell an app that can't
 * start from a test that failed.
 */
async function diagnoseAppStart(folder: string): Promise<void> {
  const log = path.join(folder, "app-output.log");
  const browserLog = path.join(folder, "webview2.log");
  const out = fs.openSync(log, "w");
  const started = Date.now();
  let app: ChildProcess;
  try {
    app = start(DESKTOP_EXE, [], {
      stdio: ["ignore", out, out],
      env: {
        ...process.env,
        TAURI_WEBVIEW_AUTOMATION: "true",
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=0 --accept-lang=en-US --enable-logging --v=0 --log-file="${browserLog}"`,
      },
    });
  } finally {
    fs.closeSync(out);
  }
  const ended = await exited(app, DIAGNOSIS_MS);
  const ports = devToolsPortFiles(WEBVIEW_DATA).filter(
    (file) => fs.statSync(file).mtimeMs >= started,
  );
  const appTask = tasks(`PID eq ${app.pid ?? 0}`);
  const browsers = tasks("IMAGENAME eq msedgewebview2.exe");
  const commandLines = webView2BrowserCommandLines();
  killTree(app);
  await exited(app, WAIT_MS);
  const lines = [
    "[e2e] Diagnosis: the app started on its own, as msedgedriver starts it.",
    ended
      ? `  It exited within ${DIAGNOSIS_MS} ms (${app.exitCode ?? app.signalCode}${
          startErrors.has(app) ? `, ${startErrors.get(app)?.message}` : ""
        }).`
      : `  It was still running after ${DIAGNOSIS_MS} ms.`,
    ports.length > 0
      ? `  WebView2 opened its DevTools port: ${ports.join(", ")}`
      : `  WebView2 wrote no new DevToolsActivePort below ${WEBVIEW_DATA}.`,
    "--- Its output:",
    fs.readFileSync(log, "utf8") || "(none)",
    "--- The app's process (tasklist /v):",
    appTask,
    "--- WebView2's processes (tasklist /v):",
    browsers,
    "--- WebView2's browser processes' command lines:",
    commandLines,
    "--- Edge and WebView2 policies, and WEBVIEW2 variables of this process:",
    webView2Settings(),
    "--- This harness's process and Explorer (session):",
    tasks(`PID eq ${process.pid}`),
    tasks("IMAGENAME eq explorer.exe"),
    `--- The app's data folder, ${path.dirname(WEBVIEW_DATA)}:`,
    listing(path.dirname(WEBVIEW_DATA)),
    "--- WebView2's log: its warnings and errors, then its last lines:",
    chromiumLogSummary(browserLog, 40),
  ];
  console.error(lines.join("\n"));
}

/** Everything the end-to-end tests run against; see the top of this file. */
export class E2eEnvironment {
  /** The temporary folder: the service's data and its standard error. */
  private folder: string | undefined;
  private service: ChildProcess | undefined;
  private driver: ChildProcess | undefined;
  private readonly onExit = (): void => this.stopNow();

  /** Checks, builds and starts everything; stops what it started if it fails. */
  async start(): Promise<void> {
    await assertNothingInTheWay();
    build();
    const driverExe = await edgeDriver();
    // A process.exit() before stop() (a crash of the runner) still ends them.
    process.once("exit", this.onExit);
    try {
      await this.startService();
      await this.startDriver(driverExe);
    } catch (error) {
      await this.stop(false);
      throw error;
    }
  }

  /** Starts the service and waits until it serves its pipe. */
  private async startService(): Promise<void> {
    this.folder = fs.mkdtempSync(path.join(os.tmpdir(), "keitora-e2e-"));
    const data = path.join(this.folder, "data");
    const log = fs.openSync(path.join(this.folder, SERVICE_LOG), "w");
    console.log(`[e2e] keitora-service --console --data-dir ${data}`);
    try {
      // Its standard input stays open: closing it is what stops console mode.
      this.service = start(SERVICE_EXE, ["--console", "--data-dir", data], {
        stdio: ["pipe", "ignore", log],
        env: serviceEnv(process.env, process.pid),
      });
    } finally {
      fs.closeSync(log);
    }
    await waitUntil("keitora-service", this.service, pipeIsServed, () =>
      this.serviceStderr(),
    );
  }

  /** Starts tauri-driver and waits until it takes connections. */
  private async startDriver(driverExe: string): Promise<void> {
    console.log(`[e2e] tauri-driver --native-driver ${driverExe}`);
    const driver = start(
      "tauri-driver",
      [
        "--port",
        String(DRIVER_PORT),
        "--native-port",
        String(NATIVE_DRIVER_PORT),
        "--native-driver",
        driverExe,
      ],
      { stdio: ["ignore", "ignore", "inherit"] },
    );
    this.driver = driver;
    await waitUntil("tauri-driver", driver, () => accepts(DRIVER_PORT)).catch(
      (error: Error) => {
        throw new Error(
          `${error.message} If it isn't installed: ` +
            `\`cargo install tauri-driver --version ${TAURI_DRIVER_VERSION} --locked\`.`,
        );
      },
    );
  }

  private serviceStderr(): string {
    const log = this.folder && path.join(this.folder, SERVICE_LOG);
    if (log === undefined || !fs.existsSync(log)) return "";
    return `\nkeitora-service's standard error:\n${fs.readFileSync(log, "utf8")}`;
  }

  /**
   * Stops `tauri-driver` with what it started (msedgedriver, and the app if
   * it still runs), then the service, cleanly if it can, and deletes the
   * temporary folder. If `failed`, it also prints the service's standard
   * error, which goes away with the folder, and diagnoses the app's start
   * ({@link diagnoseAppStart}) while the service still runs.
   */
  async stop(failed: boolean): Promise<void> {
    if (failed) console.error(this.serviceStderr());
    if (this.driver) {
      killTree(this.driver);
      await exited(this.driver, WAIT_MS);
      this.driver = undefined;
    }
    if (failed && this.folder && this.service) {
      await diagnoseAppStart(this.folder);
    }
    if (this.service) {
      this.service.stdin?.end();
      if (!(await exited(this.service, WAIT_MS))) {
        console.error(
          "[e2e] keitora-service didn't stop when its input closed; ending it.",
        );
        killTree(this.service);
        await exited(this.service, WAIT_MS);
      }
      this.service = undefined;
    }
    this.removeFolder();
    process.removeListener("exit", this.onExit);
  }

  /** What {@link stop} does, synchronously and without the clean stop. */
  private stopNow(): void {
    if (this.driver) killTree(this.driver);
    if (this.service) killTree(this.service);
    this.removeFolder();
  }

  private removeFolder(): void {
    if (this.folder) {
      fs.rmSync(this.folder, { recursive: true, force: true, maxRetries: 10 });
      this.folder = undefined;
    }
  }
}
