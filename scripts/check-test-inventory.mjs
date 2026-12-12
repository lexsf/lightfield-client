import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repositoryRoot = fileURLToPath(new URL("../", import.meta.url));

export function parseTestNames(output) {
  const clean = output.replace(/\x1b\[[0-9;]*m/g, "");
  return clean.split(/\r?\n/).flatMap((line) => {
    const match = /^(.+): test$/.exec(line.trim());
    return match ? [match[1]] : [];
  });
}

export function validateInventory(inventory) {
  if (inventory?.version !== 1 || !Array.isArray(inventory.suites) || inventory.suites.length === 0) {
    throw new Error("Expected a version 1 inventory with at least one suite.");
  }
  const seen = new Set();
  for (const suite of inventory.suites) {
    const key = `${suite.package}/${suite.target}`;
    if (!/^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(suite.package ?? "") ||
        !/^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(suite.target ?? "") ||
        !/^M[1-9][0-9]*$/.test(suite.milestone ?? "") ||
        !Number.isSafeInteger(suite.minimumTests) || suite.minimumTests <= 0 ||
        !Array.isArray(suite.requiredTests) ||
        suite.requiredTests.some((name) => typeof name !== "string" || name.trim() === "")) {
      throw new Error(`Invalid test inventory entry: ${key}.`);
    }
    if (seen.has(key)) throw new Error(`Duplicate test inventory entry: ${key}.`);
    seen.add(key);
  }
  return inventory.suites;
}

export function cargoList(args, cwd) {
  const result = spawnSync("cargo", args, {
    cwd,
    encoding: "utf8",
    env: { ...process.env, CARGO_TERM_COLOR: "never" },
    maxBuffer: 8 * 1024 * 1024,
  });
  if (result.error) throw new Error(`Unable to run Cargo: ${result.error.message}`);
  if (result.status !== 0) {
    throw new Error(`Cargo test discovery failed (exit ${result.status ?? result.signal}).\n${result.stderr ?? ""}${result.stdout ?? ""}`);
  }
  return result.stdout;
}

export function checkInventory(inventory, { milestone, packageName, runCargo = cargoList, cwd = repositoryRoot } = {}) {
  const suites = validateInventory(inventory).filter((suite) =>
    (!milestone || suite.milestone === milestone) && (!packageName || suite.package === packageName));
  if (suites.length === 0) throw new Error(`No registered suites for ${[milestone, packageName].filter(Boolean).join(" / ") || "this inventory"}.`);
  return suites.map((suite) => {
    const args = ["test", "-p", suite.package, "--test", suite.target, "--locked", "--"];
    const names = parseTestNames(runCargo([...args, "--list"], cwd));
    const uniqueNames = new Set(names);
    const label = `${suite.milestone} ${suite.package}/${suite.target}`;
    if (uniqueNames.size !== names.length) throw new Error(`${label}: duplicate test names in discovery output.`);
    if (names.length < suite.minimumTests) {
      throw new Error(`${label}: discovered ${names.length} tests; requires at least ${suite.minimumTests}.`);
    }
    for (const required of suite.requiredTests) {
      if (!uniqueNames.has(required)) throw new Error(`${label}: missing critical test ${required}.`);
    }
    // libtest's ordinary list includes ignored tests without identifying them.
    const ignored = parseTestNames(runCargo([...args, "--ignored", "--list"], cwd));
    if (ignored.length !== 0) throw new Error(`${label}: ignored tests are not allowed: ${ignored.join(", ")}.`);
    return { ...suite, count: names.length, ignored: 0 };
  });
}

export function parseOptions(args) {
  const options = {};
  const usage = "Usage: node scripts/check-test-inventory.mjs [--milestone M1] [--package lightfield-client]";
  for (let index = 0; index < args.length; index += 2) {
    const option = args[index];
    const value = args[index + 1];
    const key = option === "--milestone" ? "milestone" : option === "--package" ? "packageName" : null;
    const valid = key === "milestone" ? /^M[1-9][0-9]*$/.test(value ?? "") : /^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(value ?? "");
    if (!key || options[key] || !valid) throw new Error(usage);
    options[key] = value;
  }
  return options;
}

export function main(args = process.argv.slice(2)) {
  const options = parseOptions(args);
  const inventory = JSON.parse(readFileSync(new URL("../tests/test-inventory.json", import.meta.url), "utf8"));
  const reports = checkInventory(inventory, options);
  for (const report of reports) {
    process.stdout.write(`${report.milestone} ${report.package}/${report.target}: ${report.count} tests, 0 ignored\n`);
  }
  process.stdout.write(`Inventory passed for ${reports.length} suites. Run the suites to verify behavior.\n`);
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
