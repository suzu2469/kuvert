// Writes design/sample-data.js (the fictional sample the mock renders) to
// crates/kuvert-core/sample.json, so the app and the mock share one source.
//   node scripts/export-sample.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const src = readFileSync(join(root, "design/sample-data.js"), "utf8");
const window = {};
vm.runInNewContext(src, { window });
const out = join(root, "crates/kuvert-core/sample.json");
writeFileSync(out, JSON.stringify(window.KUVERT_SAMPLE, null, 2) + "\n");
console.log(out);
