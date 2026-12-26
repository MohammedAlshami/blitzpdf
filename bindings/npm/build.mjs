// Compiles ../ffi to WebAssembly and makes dist/ (needs cargo and the target wasm32-unknown-unknown).
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const at = (p) => new URL(p, import.meta.url), target = "wasm32-unknown-unknown";
execFileSync("cargo", ["build", "--release", "--locked", "--target", target], {
  cwd: at("../ffi"), stdio: "inherit",
  env: { ...process.env, RUSTFLAGS: "-Ctarget-feature=+simd128,+bulk-memory -Clink-arg=-zstack-size=4194304 -Cpanic=abort" },
});
const wasm = readFileSync(at(`../ffi/target/${target}/release/blitzpdf_ffi.wasm`)).toString("base64");
const js = readFileSync(at("src/index.js"), "utf8"), types = readFileSync(at("src/index.d.ts"));
const names = ["PDFError", "extract", "tables"];
const cjs = js.replace(/^export /gm, "").replace('import("./wasm.js").then((m) => WebAssembly.compile(decode(m.default)))',
  'Promise.resolve().then(() => WebAssembly.compile(decode(require("./wasm.cjs"))))');
if (/\bimport\(|^export /m.test(cjs)) throw new Error("src/index.js has changed: look at the CommonJS build");
rmSync(at("dist"), { recursive: true, force: true });
mkdirSync(at("dist"));
const put = (name, text) => writeFileSync(at(`dist/${name}`), text);
put("index.js", js);
put("index.cjs", `"use strict";\n${cjs}\nmodule.exports = { ${names.join(", ")} };\n`);
put("index.d.ts", types);
put("index.d.cts", types);
put("wasm.js", `export default "${wasm}";\n`);
put("wasm.cjs", `module.exports = "${wasm}";\n`);
console.log(`dist/: ${Math.round((wasm.length * 3) / 4 / 1024)} KB of WebAssembly`);
