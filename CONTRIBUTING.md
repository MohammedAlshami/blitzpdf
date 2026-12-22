# Contributing

Thank you for helping. Small, focused changes are the easiest to accept. For anything big, open an issue first so nobody does
work that cannot be merged.

## The rules

1. **Correct text comes first, speed second.** A faster engine with wrong text is not faster.
2. **No dependencies.** The Rust standard library only: no crates, no C libraries.
3. **No slowdown on normal files** without a good reason. Show numbers.
4. **PDFs are hostile.** No input may cause a crash, a hang, unbounded memory or undefined behaviour. Every `unsafe` block needs a
   `SAFETY` comment that is true.
5. **One topic per pull request**, with a test that fails without your change.
6. **Do not commit PDFs** you have no right to share. Best is a small script that generates the file.

## Pull requests

`main` is protected: changes go through a pull request, CI must pass, and the maintainer approves. Then it is squashed into one commit.

1. Fork, and create a branch.
2. Make the change and run the checks below.
3. Open the pull request and fill in the template.

By contributing you agree that your work is released under the [MIT license](LICENSE). If an AI wrote part of it, say so, and make sure
you understand and have tested every line.

## Checks

```bash
cargo test --release
RUSTFLAGS="-C target-cpu=x86-64" cargo test --target-dir target/plain      # the code paths without AVX2

# build the version before your change, to compare with
git worktree add tmp/main main && (cd tmp/main && cargo build --release) && cp tmp/main/target/release/blitzpdf tmp/ref

bash race/get_corpus.sh                        # downloads 9 public PDFs
bash race/check.sh tmp/ref tmp                 # must show no DIFF, no ABORT, "0 different" and "0 with missing"
```

If your change alters the text on purpose, `check.sh` shows `DIFF`: explain why the new text is better.

After touching parsing or `unsafe` code, also run the damaged-file test:

```bash
mkdir -p target/h && cargo build
python3 tools/hostile/hostile.py tmp/ref target/release/blitzpdf target/debug/blitzpdf 1000
```

## Measuring

```bash
python3 race/ab.py tmp/ref target/release/blitzpdf -n 9            # one thread
python3 race/ab.py tmp/ref target/release/blitzpdf -n 9 -t 0       # all cores

pip install pypdfium2 pymupdf rapidfuzz
python3 race/baseline.py && python3 race/compare.py                # speed and text against PDFium and MuPDF
```

Less than 3% is noise: use more rounds and a quiet computer. Read [docs/EXPERIMENTS.md](docs/EXPERIMENTS.md) before trying a
speed idea, as it may have been tried, and [docs/DESIGN.md](docs/DESIGN.md) before changing the interpreter.
