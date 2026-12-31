# Vendored dependencies

## `gpui-kit-markdown-editor/`

- Upstream: <https://github.com/wabzqem/gpui-kit-markdown-editor>
- Version: crates.io `0.7.0` (crate SHA256 `4a14054123226ff6dd13e305a3b097945d75cb13061b2c427ec77cdc05d1efa5`, upstream commit `e9ae75d37558f1d999704fcee9f3053f50768442`)
- License: Apache-2.0 (see `gpui-kit-markdown-editor/LICENSE-APACHE`)

Local changes relative to upstream `0.7.0`:

1. `Cargo.toml` rewritten from `Cargo.toml.orig` with `gpui-kit` pinned to `=1.2.0` (which pins official `gpui = "=0.3.0"`), using explicit example targets. The `gpui-pre` feature name is upstream/gpui-kit naming; it resolves to the official `gpui` crate, not the `gpui-pre` package. The hardcoded `gpui-kit/x11` feature was moved into an opt-in `x11` crate feature so Wayland-only builds do not require `libxkbcommon-x11-dev`.
2. `src/import.rs` (`preserve_source_extensions`): added `MathSourceAtom` block and inline plugins. Upstream `gpui-base` maps unclaimed `Node::Math` (`$$...$$`) to a language-less `CodeBlock` (serialized back as a triple-backtick code fence, losing `$$`), and unclaimed `Node::InlineMath` falls back to literal text that the editor serializer escapes into `\$...\$`. `MathSourceAtom` stores the TeX value as display text and the exact original source as the node's Markdown, so both `$...$` and `$$...$$` round-trip verbatim without escaping while rendering clean TeX source chips in the editor.
3. `src/tests/round_trip.rs`: added regression coverage for block math fences and inline math preservation.
