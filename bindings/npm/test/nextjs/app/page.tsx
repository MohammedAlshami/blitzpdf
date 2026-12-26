"use client";
import { useState } from "react";
import { extract } from "blitzpdf";

export default function Page() {
  const [text, setText] = useState("");
  return (
    <main>
      <input type="file" accept="application/pdf" onChange={async (e) => {
        const file = e.target.files?.[0];
        if (file) setText(await extract(file).then((d) => d.text, (e) => `Error: ${e.message}`));
      }} />
      <pre>{text}</pre>
    </main>
  );
}
