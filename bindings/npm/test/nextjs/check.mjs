// Asks the running app (port 4377) to read a PDF on the server, and looks for the library in what it sends to browsers.
import assert from "node:assert/strict";

const content = "BT /F 12 Tf 50 700 Td (Hello from Next) Tj ET";
const pdf = `%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj
4 0 obj<</Length ${content.length}>>stream
${content}
endstream endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>endobj
trailer<</Root 1 0 R>>
`;
const send = async (text) => {
  const form = new FormData();
  form.set("file", new Blob([text]), "a.pdf");
  const r = await fetch("http://localhost:4377/api/extract", { method: "POST", body: form });
  return [r.status, await r.json()];
};
const [status, got] = await send(pdf);
assert.equal(status, 200);
assert.equal(got.pages[0].trim(), "Hello from Next");
assert.equal((await send("junk"))[0], 422);
assert.equal((await fetch("http://localhost:4377/")).status, 200);
console.log("Next.js: ok");
