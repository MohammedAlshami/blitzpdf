import { extract } from "./lib/index.js";

addEventListener("message", async ({ data }) => {
  try {
    if (!data) return void (await extract(new Uint8Array()).catch(() => {}), postMessage({ ready: true })); // loads the library
    const start = performance.now();
    const { text, pageCount } = await extract(data);
    postMessage({ text, pageCount, ms: performance.now() - start });
  } catch (e) {
    postMessage({ error: e.message });
  }
});
