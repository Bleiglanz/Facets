// Reads the JSON summary of cargo llvm-cov and prints the line coverage of the modules that
// hold the logic of implementation3.md section 5 (scripts/coverage-rust.txt). Handlers,
// templates and start-up code are not counted. Fails below the minimum given as argument.
import { readFileSync } from "node:fs";
import path from "node:path";

const [, , jsonPath, listPath, minArg] = process.argv;
const min = Number(minArg ?? 0);
const wanted = readFileSync(listPath, "utf8")
  .split("\n")
  .map((l) => l.replace(/#.*/, "").trim())
  .filter(Boolean);
const files = JSON.parse(readFileSync(jsonPath, "utf8")).data[0].files;
const byName = new Map(files.map((f) => [path.relative(process.cwd(), f.filename), f.summary.lines]));

let count = 0;
let covered = 0;
let failed = false;
console.log("Rust line coverage of the logic modules");
for (const name of wanted) {
  const l = byName.get(name);
  if (!l) {
    console.log(`  ${name.padEnd(34)} not in the coverage report`);
    failed = true;
    continue;
  }
  count += l.count;
  covered += l.covered;
  console.log(`  ${name.padEnd(34)} ${l.percent.toFixed(1).padStart(5)} %  (${l.covered}/${l.count})`);
}
const total = count ? (100 * covered) / count : 0;
console.log(`  ${"all logic modules".padEnd(34)} ${total.toFixed(1).padStart(5)} %  (${covered}/${count}), minimum ${min} %`);
if (failed || total < min) {
  console.log("coverage is below the minimum");
  process.exit(1);
}
