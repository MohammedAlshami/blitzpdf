import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { test } from "node:test";
import * as esm from "blitzpdf";

const cjs = createRequire(import.meta.url)("blitzpdf");

/** A PDF with one line of text on each page. */
function pdf(...pages) {
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    `<</Type/Pages/Count ${pages.length}/Kids[${pages.map((_, k) => `${4 + 2 * k} 0 R`).join(" ")}]>>`,
    "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",
  ];
  pages.forEach((text, k) => {
    const content = `BT /F 12 Tf 50 700 Td (${text}) Tj ET`;
    objects.push(`<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents ${5 + 2 * k} 0 R/Resources<</Font<</F 3 0 R>>>>>>`);
    objects.push(`<</Length ${content.length}>>stream\n${content}\nendstream`);
  });
  return Buffer.from("%PDF-1.4\n" + objects.map((o, i) => `${i + 1} 0 obj${o}endobj\n`).join("") + "trailer<</Root 1 0 R>>\n", "latin1");
}

for (const [name, lib] of [["import", esm], ["require", cjs]]) {
  test(`${name}: text and pages`, async () => {
    const doc = await lib.extract(pdf("Hello world", "Second caf\xe9"));
    assert.equal(doc.pageCount, 2);
    assert.deepEqual(doc.pages.map((p) => p.trim()), ["Hello world", "Second caf\xe9"]);
    assert.equal(doc.text, doc.pages.join("\f"));
  });

  test(`${name}: every kind of source`, async () => {
    const b = pdf("Hi"), copy = new Uint8Array(b);
    const more = new Uint8Array(b.length + 7);
    more.set(b, 5);
    const sources = [b, copy, copy.buffer, new DataView(copy.buffer), more.subarray(5, 5 + b.length), new Blob([copy]), new Response(copy)];
    for (const s of sources) assert.equal((await lib.extract(s)).text.trim(), "Hi");
  });

  test(`${name}: errors`, async () => {
    for (const bad of [new Uint8Array(), Buffer.from("not a pdf"), Buffer.from("%PDF-1.4")])
      await assert.rejects(lib.extract(bad), lib.PDFError);
    for (const bad of [undefined, null, "paper.pdf", 5, {}]) await assert.rejects(lib.extract(bad), TypeError);
    assert.equal((await lib.extract(pdf("still fine"))).text.trim(), "still fine");
  });

  test(`${name}: many at once`, async () => {
    const got = await Promise.all(Array.from({ length: 200 }, (_, k) => lib.extract(pdf(`File ${k}`))));
    got.forEach((d, k) => assert.equal(d.text.trim(), `File ${k}`));
  });

  test(`${name}: tables`, async () => assert.deepEqual(await lib.tables(pdf("No table")), []));
}
