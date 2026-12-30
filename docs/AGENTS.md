# Documentation guide

Use the platform split in [Runtime architecture](architecture/README.md) when documenting player features. Use CI, packaging scripts and source code to check commands and claims. Keep the two root READMEs aligned.

- Record release-specific changes under [releases](releases/) and preserve published release notes.
- Document bundled native runtimes and checksums in [native-deps](native-deps/README.md).
- See the [plugin documentation guide](plugins/AGENTS.md) for SDK 1.6 and historical material.
- Keep the [English](architecture/roadmap.md) and [Chinese](architecture/roadmap.zh-CN.md) roadmaps aligned. Describe shipped APIs in the SDK guide and planned capabilities in the roadmap.

## Release notes

- Generate a fresh 3:1 banner for every release with imagegen. Use one abstract visual inspired by the main user benefit, a readable OpenPlayer wordmark and the version. Check the text and exact aspect ratio. Store the artwork in `docs/assets/releases/vX.Y.Z.png` before tagging.
- Put the banner first in `docs/releases/vX.Y.Z.md`, using the full raw GitHub URL at the release tag so the image also renders on GitHub Releases. Keep the GitHub title short.
- Open with a short description of what people will notice during everyday use. For performance changes, pair the numbers with a plain-language explanation, a compact comparison table, the test conditions and relevant trade-offs. Link to the benchmarks for implementation details.
- Give other meaningful changes a sentence each, naming the action and what improves. Include a useful shortcut or a way to try the change when available. Keep Chinese and English aligned.

Run `git diff --check` and verify new relative links.
