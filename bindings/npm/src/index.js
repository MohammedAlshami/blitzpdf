// The library is WebAssembly inside a JavaScript file, so that no bundler has
// to be told about it. It is loaded at the first call.

const TEXT = 0, TABLES = 1;
/** WebAssembly memory never shrinks: above this, start afresh. */
const LARGE = 256 * 1024 * 1024;

export class PDFError extends Error {
  constructor(message, options) {
    super(message, options);
    this.name = "PDFError";
  }
}

let compiled, instance;

function decode(base64) {
  if (typeof Buffer !== "undefined") return Buffer.from(base64, "base64");
  const text = atob(base64), bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

async function load() {
  compiled ??= import("./wasm.js").then((m) => WebAssembly.compile(decode(m.default)));
  try {
    const module = await compiled;
    // From here to the end of a call nothing waits, so calls never mix.
    instance ??= new WebAssembly.Instance(module, {}).exports;
    return instance;
  } catch (e) {
    compiled = undefined;
    throw e;
  }
}

async function bytesOf(source) {
  if (source instanceof Uint8Array) return source;
  if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
  if (source && typeof source.arrayBuffer === "function") return new Uint8Array(await source.arrayBuffer());
  const kind = Object.prototype.toString.call(source);
  if (kind === "[object ArrayBuffer]" || kind === "[object SharedArrayBuffer]") return new Uint8Array(source);
  throw new TypeError("expected the bytes of a PDF: Uint8Array, Buffer, ArrayBuffer, Blob, File or Response");
}

async function read(source, what) {
  const data = await bytesOf(source);
  const lib = await load();
  try {
    const at = lib.romapdf_alloc(data.length) >>> 0;
    if (!at) throw new PDFError("not enough memory for this file");
    new Uint8Array(lib.memory.buffer, at, data.length).set(data);
    const reply = lib.romapdf_read(at, data.length, what, 1);
    lib.romapdf_release(at, data.length);
    const from = lib.romapdf_data(reply) >>> 0;
    const text = new TextDecoder("utf-8", { ignoreBOM: true }).decode(new Uint8Array(lib.memory.buffer, from, lib.romapdf_len(reply)));
    const ok = lib.romapdf_ok(reply), pages = lib.romapdf_pages(reply);
    lib.romapdf_free(reply);
    if (lib.memory.buffer.byteLength > LARGE) instance = undefined;
    if (!ok) throw new PDFError(text);
    return { text, pages };
  } catch (e) {
    if (e instanceof PDFError) throw e;
    // It stopped in the middle: nothing in its memory can be trusted.
    instance = undefined;
    throw new PDFError("internal error: this PDF could not be read", { cause: e });
  }
}

/** Reads the text of a PDF. */
export async function extract(source) {
  const { text, pages } = await read(source, TEXT);
  return { text, pages: pages ? text.split("\f") : [], pageCount: pages };
}

/** Finds the tables that have a caption such as "Table 3". */
export async function tables(source) {
  return JSON.parse((await read(source, TABLES)).text);
}
