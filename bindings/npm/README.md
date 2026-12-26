# blitzpdf for Node.js, Next.js and the browser

Very fast PDF text extraction. Written in Rust and compiled to WebAssembly: no native build, no other packages, no bundler settings.

```bash
npm install https://github.com/MohammedAlshami/blitzpdf/releases/download/v0.3.0/blitzpdf-0.3.0.tgz
```

```js
import { readFile } from "node:fs/promises";
import { extract } from "blitzpdf";

const { text, pages, pageCount } = await extract(await readFile("paper.pdf"));
```

`extract` takes the bytes of a PDF: a `Buffer`, `Uint8Array`, `ArrayBuffer`, `Blob`, a `File` from a form, or a `fetch` response. It
rejects with `PDFError` if the file is not a readable PDF. `tables(source)` finds the tables that have a caption such as "Table 3".
TypeScript types are included, and `require("blitzpdf")` works too.

## Next.js

On the server, in a route handler (`app/api/extract/route.ts`):

```ts
import { extract, PDFError } from "blitzpdf";

export async function POST(request: Request) {
  const file = (await request.formData()).get("file");
  if (!(file instanceof Blob)) return Response.json({ error: "no file" }, { status: 400 });
  try {
    const { pages, pageCount } = await extract(file);
    return Response.json({ pageCount, pages });
  } catch (e) {
    if (e instanceof PDFError) return Response.json({ error: e.message }, { status: 422 });
    throw e;
  }
}
```

Or in the browser, so that the file never leaves the computer of the visitor:

```tsx
"use client";
import { extract } from "blitzpdf";

<input type="file" onChange={async (e) => console.log((await extract(e.target.files![0])).text)} />
```

Use the Node.js runtime, which is the default. The Edge runtime does not allow WebAssembly that is compiled while the program runs.

## Good to know

- Reading blocks the thread it runs on: a few milliseconds for a paper, more for a book. In a busy server or a smooth page, call it in a
  worker.
- It uses one core. The [command-line program and the Python package](https://github.com/MohammedAlshami/blitzpdf) use all of them.
- Scanned pages give no text (there is no OCR), and files that need a password are rejected.
- Before you use it on files from strangers, read the [limits](https://github.com/MohammedAlshami/blitzpdf#limits).

MIT license.
