"""python -m blitzpdf FILE.pdf : prints the text."""
import sys

from . import PDFError, extract


def main() -> int:
    if len(sys.argv) != 2 or sys.argv[1] in ("-h", "--help"):
        print("usage: python -m blitzpdf FILE.pdf", file=sys.stderr)
        return 2
    try:
        text = extract(sys.argv[1]).text
    except (OSError, PDFError) as e:
        print(f"{sys.argv[1]}: {e}", file=sys.stderr)
        return 1
    sys.stdout.buffer.write(text.encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
