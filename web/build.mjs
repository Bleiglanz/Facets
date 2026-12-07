// Bundles web/ into static/dist/ with content-hashed names and writes manifest.json,
// which maps logical names ("app.js", "app.css", "theme.js") to the hashed files.
import * as esbuild from "esbuild";
import { rmSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

const outdir = "static/dist";
rmSync(outdir, { recursive: true, force: true });
mkdirSync(outdir, { recursive: true });

const common = {
  bundle: true,
  minify: true,
  sourcemap: false,
  target: ["es2022", "chrome111", "firefox114", "safari16.4"],
  logLevel: "warning",
  metafile: true,
  legalComments: "none",
};

// The application: ES modules with code splitting, so the editor and the grid load on demand.
const app = await esbuild.build({
  ...common,
  entryPoints: { app: "web/app.ts" },
  format: "esm",
  splitting: true,
  outdir,
  entryNames: "[name]-[hash]",
  chunkNames: "chunks/[name]-[hash]",
  loader: { ".svg": "text" },
});

// Theme bootstrap: a classic script that runs before the first paint.
const theme = await esbuild.build({
  ...common,
  entryPoints: { theme: "web/theme.ts" },
  format: "iife",
  outdir,
  entryNames: "[name]-[hash]",
});

// Styles.
const css = await esbuild.build({
  ...common,
  entryPoints: { app: "web/styles/index.css" },
  outdir,
  entryNames: "[name]-[hash]",
});

const manifest = {};
for (const result of [app, theme, css]) {
  for (const [file, info] of Object.entries(result.metafile.outputs)) {
    if (!info.entryPoint) continue;
    const ext = path.extname(file);
    const name = path.basename(file).replace(/-[A-Z0-9]+(\.\w+)$/, "$1");
    manifest[name.endsWith(ext) ? name : name + ext] = path.relative(outdir, file);
  }
}
writeFileSync(path.join(outdir, "manifest.json"), JSON.stringify(manifest, null, 2));
console.log("built", Object.keys(manifest).join(", "));
