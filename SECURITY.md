# Security

blitzpdf reads files that anybody may have made. A PDF should never be able to do more than give you wrong or missing text.

## What you can rely on

- **Memory safety.** No PDF may read or write outside a buffer. `unsafe` is used in few places, each with the reason why it is sound,
  and the fuzzer runs under AddressSanitizer.
- **It ends.** The work for a document is counted and has a limit that grows with the size of the file (`Doc::spend`).
- **Memory has a limit.** What is kept for a document may take 512 MB plus 256 times the size of the file, at most 8 GB
  (`Doc::hold`). Buffers in use for a moment come on top of that.
- **Nothing in a PDF chooses where files are written.** Output names come from your command line, or are page and object numbers.
- A PDF cannot run code, open other files or use the network: there is no JavaScript, no launching and no following of links.

A file that runs into a limit still gives the text up to there, without an error.

## What you should still do

These limits are made so that honest files never meet them, which leaves room for a small file to keep a core busy for some seconds. If
strangers can send you files:

- run blitzpdf in a process of its own with a time and a memory limit (`timeout`, `prlimit`, a container), and refuse huge files;
- as a library, expect `extract` to panic on a file that hits a bug. Catch it with `std::panic::catch_unwind`; `extract_many` does so
  itself. Do not build with `panic = "abort"`;
- treat the text as untrusted input. It can hold any characters, control characters too: escape it before you put it into a page, a
  shell, a terminal or a prompt;
- do not let others change a file while it is read. If it gets shorter, blitzpdf notices and says so; if its content changes, the text
  is a mixture.

The test page (`serve`) is a tool for your own computer. It only listens there and turns away requests from other web sites. Do not make
it reachable from a network.

## Reporting a problem

Please do not open a public issue for memory corruption, reading outside a buffer, or anything that could run code. Use
**[Report a vulnerability](https://github.com/MohammedAlshami/blitzpdf/security/advisories/new)** instead, and include the file or a
script that makes it.

A file that makes blitzpdf crash, hang or use far more memory than described above is a bug, too, and can go into a normal issue.
Only the newest version on `main` gets fixes.
