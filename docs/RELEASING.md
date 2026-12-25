# Making a release

Version numbers follow [semver](https://semver.org). Before 1.0 a change of the middle number may break code that uses the library. Text
that comes out differently on purpose is not a break, but it must be in the changelog.

1. `main` is green, and no open issue is marked as a security problem.
2. Correct and fast: `bash race/check.sh REF tmp` against the last release, and `python3 race/ab.py REF target/release/blitzpdf`, with
   and without `-t 0`. No slowdown over 3% that is not explained in the changelog.
3. Safe: the damaged files of [CONTRIBUTING.md](../CONTRIBUTING.md#hostile-files) with a seed never used before and at least 100,000
   files, once with AddressSanitizer.
4. Did the public interface change? `cargo doc --no-deps` and compare with the last release. That decides the number.
5. In one pull request: the version in `Cargo.toml` and `Cargo.lock`, and in `CHANGELOG.md` the heading "Unreleased" becomes the version
   and the date.
6. `cargo publish --dry-run`, then `cargo package --list`: no PDFs, nothing private, nothing large that is not needed.
7. After the merge: `git tag -s vX.Y.Z && git push origin vX.Y.Z`, then a GitHub release with the text of the changelog.
8. `cargo publish`. This cannot be undone, only yanked.
9. If it fixes a security problem: publish the advisory, and say which versions have the problem.
