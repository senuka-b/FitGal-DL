import { describe, it, expect } from "vitest";
import type { RunnerPick, RunnerReport } from "./api";
import {
  defaultLaunch,
  describeLaunch,
  formatEnvText,
  launchChanged,
  parseEnvText,
  pickFromKey,
  runnerKey,
  runnerOptions,
} from "./launch";

describe("parseEnvText", () => {
  it("reads NAME=value lines, keeping extra equals signs in the value", () => {
    expect(parseEnvText("A=1\nB=x=y")).toEqual({
      env: [
        { name: "A", value: "1" },
        { name: "B", value: "x=y" },
      ],
      errors: [],
    });
  });
  it("skips blank lines and comments but counts them in line numbers", () => {
    const result = parseEnvText("# note\n\nA=1\n   \n  # indented\nC=");
    expect(result.env).toEqual([
      { name: "A", value: "1" },
      { name: "C", value: "" },
    ]);
    expect(result.errors).toEqual([]);
  });
  it("reports a bad name and a missing equals sign by line number", () => {
    const result = parseEnvText("A=1\n1BAD=x\nnoequals\nGOOD=2");
    expect(result.env).toEqual([
      { name: "A", value: "1" },
      { name: "GOOD", value: "2" },
    ]);
    expect(result.errors).toHaveLength(2);
    expect(result.errors[0].startsWith("Line 2: ")).toBe(true);
    expect(result.errors[1].startsWith("Line 3: ")).toBe(true);
  });
  it("accepts CRLF text and an empty name is invalid", () => {
    expect(parseEnvText("A=1\r\nB=2\r\n").env).toEqual([
      { name: "A", value: "1" },
      { name: "B", value: "2" },
    ]);
    expect(parseEnvText("=x").errors[0].startsWith("Line 1: ")).toBe(true);
  });
});

describe("formatEnvText", () => {
  it("round trips through parseEnvText", () => {
    const env = [
      { name: "A", value: "1" },
      { name: "B", value: "x=y" },
      { name: "C", value: "" },
    ];
    expect(formatEnvText(env)).toBe("A=1\nB=x=y\nC=");
    expect(parseEnvText(formatEnvText(env)).env).toEqual(env);
    expect(formatEnvText([])).toBe("");
  });
});

describe("runner keys", () => {
  it("round trips every pick", () => {
    const picks: RunnerPick[] = [
      { kind: "auto" },
      { kind: "wine" },
      { kind: "proton", folder: "/a/GE-Proton9" },
      { kind: "proton", folder: "/a:b/with space" },
    ];
    for (const pick of picks) expect(pickFromKey(runnerKey(pick))).toEqual(pick);
    expect(runnerKey({ kind: "auto" })).toBe("auto");
    expect(runnerKey({ kind: "wine" })).toBe("wine");
    expect(runnerKey({ kind: "proton", folder: "/p" })).toBe("proton:/p");
  });
  it("reads an unknown key as auto", () => {
    expect(pickFromKey("nonsense")).toEqual({ kind: "auto" });
  });
});

describe("runnerOptions", () => {
  const report: RunnerReport = {
    wine: "/usr/bin/wine64",
    protons: [
      { name: "Proton 9", folder: "/s/Proton 9", source: "steam" },
      { name: "GE-Proton9-1", folder: "/c/GE-Proton9-1", source: "custom" },
    ],
  };
  const auto: RunnerPick = { kind: "auto" };

  it("lists default, wine and each proton", () => {
    expect(runnerOptions(report, auto)).toEqual([
      { key: "auto", label: "Use app default" },
      { key: "wine", label: "Wine (/usr/bin/wine64)" },
      { key: "proton:/s/Proton 9", label: "Proton 9 (Steam)" },
      { key: "proton:/c/GE-Proton9-1", label: "GE-Proton9-1 (custom)" },
    ]);
  });
  it("without a report only the default shows", () => {
    expect(runnerOptions(null, auto)).toEqual([{ key: "auto", label: "Use app default" }]);
  });
  it("hides wine when it is not found, unless it is the current pick", () => {
    const noWine = { ...report, wine: null };
    expect(runnerOptions(noWine, auto).map((o) => o.key)).not.toContain("wine");
    expect(runnerOptions(noWine, { kind: "wine" }).map((o) => o.key)).toContain("wine");
    expect(runnerOptions(null, { kind: "wine" }).map((o) => o.key)).toEqual(["auto", "wine"]);
  });
  it("keeps a vanished current proton folder as not found, and not a present one twice", () => {
    const gone = runnerOptions(report, { kind: "proton", folder: "/gone/Proton" });
    expect(gone[gone.length - 1]).toEqual({ key: "proton:/gone/Proton", label: "/gone/Proton (not found)" });
    const present = runnerOptions(report, { kind: "proton", folder: "/s/Proton 9" });
    expect(present).toHaveLength(4);
    expect(runnerOptions(null, { kind: "proton", folder: "/s/Proton 9/" })).toEqual([
      { key: "auto", label: "Use app default" },
      { key: "proton:/s/Proton 9/", label: "Proton 9" },
    ]);
  });
});

describe("defaultLaunch", () => {
  it("is auto, shared prefix, no args or variables", () => {
    expect(defaultLaunch()).toEqual({ runner: { kind: "auto" }, own_prefix: false, args: "", env: [] });
  });
  it("returns a fresh object each time", () => {
    expect(defaultLaunch()).not.toBe(defaultLaunch());
    expect(defaultLaunch().env).not.toBe(defaultLaunch().env);
  });
});

describe("describeLaunch", () => {
  it("is empty for default settings", () => {
    expect(describeLaunch(defaultLaunch())).toBe("");
  });
  it("lists runner, own prefix and option count", () => {
    expect(
      describeLaunch({
        runner: { kind: "wine" },
        own_prefix: true,
        args: "-windowed",
        env: [{ name: "A", value: "1" }],
      }),
    ).toBe("Wine, own prefix, 2 options");
  });
  it("names a Proton by its folder and counts one option singular", () => {
    expect(
      describeLaunch({
        runner: { kind: "proton", folder: "/x/GE-Proton9" },
        own_prefix: false,
        args: "  ",
        env: [{ name: "A", value: "1" }],
      }),
    ).toBe("GE-Proton9, 1 option");
  });
});

describe("launchChanged", () => {
  it("is false for equal settings and true for any field difference", () => {
    const a = defaultLaunch();
    expect(launchChanged(a, defaultLaunch())).toBe(false);
    expect(launchChanged(a, { ...a, own_prefix: true })).toBe(true);
    expect(launchChanged(a, { ...a, args: "x" })).toBe(true);
    expect(launchChanged(a, { ...a, runner: { kind: "wine" } })).toBe(true);
    expect(launchChanged(a, { ...a, env: [{ name: "A", value: "" }] })).toBe(true);
    expect(
      launchChanged(
        { ...a, runner: { kind: "proton", folder: "/a" } },
        { ...a, runner: { kind: "proton", folder: "/b" } },
      ),
    ).toBe(true);
  });
});
