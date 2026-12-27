import { execFileSync } from "node:child_process";
import { join } from "node:path";

// Hosted runners already have the redistributable, so a successful launch
// there cannot tell us whether a fresh Windows machine can load the sidecar.
export function verifyWindowsSidecarImports(report) {
  const imports = report.split(/\r?\n/).map(line => line.trim()).filter(line => /\.dll$/i.test(line));
  if (!imports.length) throw new Error("dumpbin reported no DLL imports for orkworksd.exe");
  const runtime = imports.filter(name => /^(vcruntime|msvcp|concrt|vcomp|vcamp)\d+.*\.dll$/i.test(name));
  if (runtime.length) {
    throw new Error(`Windows sidecar requires the Visual C++ Redistributable: ${runtime.join(", ")}`);
  }
}

export function verifyWindowsSidecar(binary) {
  const vswhere = join(process.env["ProgramFiles(x86)"], "Microsoft Visual Studio", "Installer", "vswhere.exe");
  const tools = execFileSync(vswhere, [
    "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
    "-find", "VC\\Tools\\MSVC\\*\\bin\\Hostx64\\x64\\dumpbin.exe",
  ], { encoding: "utf8" });
  const dumpbin = tools.trim().split(/\r?\n/)[0];
  if (!dumpbin) throw new Error("MSVC dumpbin.exe is required to check the Windows sidecar");
  verifyWindowsSidecarImports(execFileSync(dumpbin, ["/nologo", "/dependents", binary], { encoding: "utf8" }));
}
