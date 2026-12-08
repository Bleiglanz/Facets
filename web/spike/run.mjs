// Bundles fixture.ts for Node (the editor packages are ES modules with bare imports) and runs it.
import * as esbuild from "esbuild";
import { mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const outdir = path.join(here, "../../target/spike");
mkdirSync(outdir, { recursive: true });
// One bundle per process: the tests run in parallel and must not share the file.
const outfile = path.join(outdir, `fixture-${process.pid}.mjs`);
await esbuild.build({
  entryPoints: [path.join(here, "fixture.ts")],
  bundle: true,
  platform: "node",
  format: "esm",
  outfile,
  logLevel: "warning",
});
try {
  await import(pathToFileURL(outfile).href);
} finally {
  rmSync(outfile, { force: true });
}
