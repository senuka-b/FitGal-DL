// Pure helpers for the per-game run settings: environment text, the runner select.

import type { EnvVar, LaunchSettings, RunnerPick, RunnerReport } from "./api";

const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

/**
 * Reads one `NAME=value` per line. The value is everything after the first `=`.
 * Blank lines and lines starting with `#` are skipped; bad lines are reported
 * as `Line N: ...` (N counts every line) and left out of `env`.
 */
export function parseEnvText(text: string): { env: EnvVar[]; errors: string[] } {
  const env: EnvVar[] = [];
  const errors: string[] = [];
  text.split(/\r?\n/).forEach((raw, index) => {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) return;
    const at = raw.indexOf("=");
    if (at < 0) {
      errors.push(`Line ${index + 1}: expected NAME=value`);
      return;
    }
    const name = raw.slice(0, at).trim();
    if (!NAME.test(name)) {
      errors.push(`Line ${index + 1}: "${name}" is not a valid variable name`);
      return;
    }
    env.push({ name, value: raw.slice(at + 1) });
  });
  return { env, errors };
}

/** The text form of a variable list, one `NAME=value` per line. */
export function formatEnvText(env: EnvVar[]): string {
  return env.map((v) => `${v.name}=${v.value}`).join("\n");
}

/** The select value of a runner pick: `auto`, `wine` or `proton:<folder>`. */
export function runnerKey(pick: RunnerPick): string {
  return pick.kind === "proton" ? `proton:${pick.folder}` : pick.kind;
}

/** Inverse of `runnerKey`; an unknown key reads as `auto`. */
export function pickFromKey(key: string): RunnerPick {
  if (key === "wine") return { kind: "wine" };
  if (key.startsWith("proton:")) return { kind: "proton", folder: key.slice("proton:".length) };
  return { kind: "auto" };
}

/** The runner select's options for the scan result and the game's current pick. */
export function runnerOptions(
  report: RunnerReport | null,
  current: RunnerPick,
): { key: string; label: string }[] {
  const options = [{ key: "auto", label: "Use app default" }];
  if (report?.wine || current.kind === "wine") {
    options.push({ key: "wine", label: report?.wine ? `Wine (${report.wine})` : "Wine" });
  }
  for (const install of report?.protons ?? []) {
    const suffix = install.source === "steam" ? "Steam" : "custom";
    options.push({ key: `proton:${install.folder}`, label: `${install.name} (${suffix})` });
  }
  if (current.kind === "proton" && !options.some((o) => o.key === runnerKey(current))) {
    const base = current.folder.split(/[\\/]/).filter(Boolean).pop() ?? current.folder;
    options.push({ key: runnerKey(current), label: report ? `${current.folder} (not found)` : base });
  }
  return options;
}

/** The settings of a game that was never configured. */
export function defaultLaunch(): LaunchSettings {
  return { runner: { kind: "auto" }, own_prefix: false, args: "", env: [] };
}

/** A short summary of what is set, such as "Wine, own prefix, 2 options"; empty when nothing is. */
export function describeLaunch(launch: LaunchSettings): string {
  const parts: string[] = [];
  if (launch.runner.kind === "wine") parts.push("Wine");
  if (launch.runner.kind === "proton") {
    parts.push(launch.runner.folder.split(/[\\/]/).filter(Boolean).pop() ?? launch.runner.folder);
  }
  if (launch.own_prefix) parts.push("own prefix");
  const options = launch.env.length + (launch.args.trim() === "" ? 0 : 1);
  if (options > 0) parts.push(`${options} ${options === 1 ? "option" : "options"}`);
  return parts.join(", ");
}

/** True when the two settings differ in any field. */
export function launchChanged(saved: LaunchSettings, edited: LaunchSettings): boolean {
  return (
    runnerKey(saved.runner) !== runnerKey(edited.runner) ||
    saved.own_prefix !== edited.own_prefix ||
    saved.args !== edited.args ||
    formatEnvText(saved.env) !== formatEnvText(edited.env)
  );
}
