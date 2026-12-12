import test from "node:test";
import assert from "node:assert/strict";
import { checkInventory, parseOptions, parseTestNames } from "../check-test-inventory.mjs";

const suite = { package: "client", target: "contract", milestone: "M1", minimumTests: 2, requiredTests: ["critical"] };
const inventory = { version: 1, suites: [suite] };
const listing = "critical: test\nother: test\n\n2 tests, 0 benchmarks\n";
const successfulRunner = (args) => args.includes("--ignored") ? "0 tests, 0 benchmarks\n" : listing;

test("parses only test names, preserving module paths", () => {
  assert.deepEqual(parseTestNames("module::case: test\r\nnot_a_test: benchmark\r\n1 test, 1 benchmark\r\n"), ["module::case"]);
});

test("checks normal and ignored inventories without running bodies", () => {
  const calls = [];
  const reports = checkInventory(inventory, { runCargo: (args) => { calls.push(args); return successfulRunner(args); } });
  assert.equal(reports[0].count, 2);
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[0], ["test", "-p", "client", "--test", "contract", "--locked", "--", "--list"]);
  assert.deepEqual(calls[1], ["test", "-p", "client", "--test", "contract", "--locked", "--", "--ignored", "--list"]);
});

test("rejects an empty suite instead of accepting a green Cargo exit", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: () => "0 tests, 0 benchmarks\n" }), /discovered 0/);
});

test("rejects fewer cases than the declared milestone minimum", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: () => "critical: test\n" }), /requires at least 2/);
});

test("rejects a missing named critical case", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: () => "other: test\nanother: test\n" }), /missing critical test critical/);
});

test("rejects ignored cases even when the normal count passes", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: (args) => args.includes("--ignored") ? "critical: test\n" : listing }), /ignored tests are not allowed/);
});

test("propagates missing-target or other Cargo discovery failures", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: () => { throw new Error("Cargo test discovery failed: no target contract"); } }), /no target contract/);
});

test("filters milestones and rejects a selector with no registered suites", () => {
  const many = { version: 1, suites: [suite, { ...suite, target: "future", milestone: "M2" }] };
  assert.equal(checkInventory(many, { milestone: "M1", runCargo: successfulRunner }).length, 1);
  assert.throws(() => checkInventory(many, { milestone: "M3", runCargo: successfulRunner }), /No registered suites/);
});

test("rejects duplicate registrations and invalid minimums", () => {
  assert.throws(() => checkInventory({ version: 1, suites: [suite, suite] }), /Duplicate/);
  assert.throws(() => checkInventory({ version: 1, suites: [{ ...suite, minimumTests: 0 }] }), /Invalid/);
});

test("rejects duplicate discovered names rather than inflating the count", () => {
  assert.throws(() => checkInventory(inventory, { runCargo: () => "critical: test\ncritical: test\n" }), /duplicate test names/);
});

test("package filtering never invokes a different platform package", () => {
  const many = { version: 1, suites: [suite, { ...suite, package: "desktop" }] };
  const reports = checkInventory(many, { packageName: "client", milestone: "M1", runCargo: (args) => {
    assert.equal(args[2], "client");
    return successfulRunner(args);
  } });
  assert.equal(reports.length, 1);
  assert.throws(() => checkInventory(many, { packageName: "missing", runCargo: successfulRunner }), /No registered suites/);
});

test("CLI selectors are order-independent and optional", () => {
  assert.deepEqual(parseOptions([]), {});
  assert.deepEqual(parseOptions(["--milestone", "M3"]), { milestone: "M3" });
  assert.deepEqual(parseOptions(["--package", "lightfield-client", "--milestone", "M3"]), { packageName: "lightfield-client", milestone: "M3" });
});

test("CLI rejects duplicate, malformed, missing and unknown selectors", () => {
  for (const args of [["--milestone"], ["--package"], ["--milestone", "M0"], ["--package", "../core"], ["--ignore", "all"], ["--milestone", "M1", "--milestone", "M3"]]) {
    assert.throws(() => parseOptions(args), /Usage:/);
  }
});
