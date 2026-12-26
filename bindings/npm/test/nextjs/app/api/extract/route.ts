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
