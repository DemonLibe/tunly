// Скачивает sing-box под текущую платформу и кладёт его туда, где его ждёт
// Tauri: src-tauri/binaries/sing-box-<target-triple>[.exe].
//
//   pnpm fetch-core                 # версия по умолчанию
//   SING_BOX_VERSION=1.14.3 pnpm fetch-core
import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const VERSION = process.env.SING_BOX_VERSION ?? "1.14.3";
const root = join(dirname(fileURLToPath(import.meta.url)), "..");

const triple =
  process.env.TARGET_TRIPLE ??
  execFileSync("rustc", ["-vV"], { encoding: "utf8" }).match(/^host: (\S+)$/m)[1];

const OS = { linux: "linux", darwin: "darwin", windows: "windows" };
const ARCH = { x86_64: "amd64", aarch64: "arm64" };
const os = Object.keys(OS).find((k) => triple.includes(k));
const arch = ARCH[triple.split("-")[0]];
if (!os || !arch) throw new Error(`Платформа ${triple} не поддерживается этим скриптом`);

const isWindows = os === "windows";
const name = `sing-box-${VERSION}-${OS[os]}-${arch}`;
const archive = `${name}.${isWindows ? "zip" : "tar.gz"}`;
const url = `https://github.com/SagerNet/sing-box/releases/download/v${VERSION}/${archive}`;

console.log(`Загрузка ${url}`);
const res = await fetch(url);
if (!res.ok) throw new Error(`HTTP ${res.status} при загрузке ${url}`);

const tmp = mkdtempSync(join(tmpdir(), "sing-box-"));
try {
  const archivePath = join(tmp, archive);
  writeFileSync(archivePath, Buffer.from(await res.arrayBuffer()));
  if (!isWindows) {
    execFileSync("tar", ["-xzf", archivePath, "-C", tmp]);
  } else if (process.platform === "win32") {
    // Системный bsdtar умеет zip; GNU tar из Git, который может стоять в PATH раньше, — нет.
    execFileSync(join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe"), ["-xf", archivePath, "-C", tmp]);
  } else {
    execFileSync("unzip", ["-q", archivePath, "-d", tmp]);
  }

  const exe = isWindows ? "sing-box.exe" : "sing-box";
  const dir = join(root, "src-tauri", "binaries");
  mkdirSync(dir, { recursive: true });
  const target = join(dir, `sing-box-${triple}${isWindows ? ".exe" : ""}`);
  const extracted = readdirSync(tmp).find((d) => d.startsWith("sing-box-") && !d.endsWith(".zip") && !d.endsWith(".gz"));
  copyFileSync(join(tmp, extracted, exe), target);
  if (!isWindows) chmodSync(target, 0o755);
  console.log(`Готово: ${target}`);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
