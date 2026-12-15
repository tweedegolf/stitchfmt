# stitchfmt

Format, check and highlight Askama HTML templates from the command line, your editor or the Rust library.

## Formatting options

Set any of these keys in `stitchfmt.toml`. Omitted keys use their defaults. String values must be quoted in TOML. Unknown keys and invalid values are errors.

| Option | Default | Accepted values and behavior |
| --- | --- | --- |
| `print_width` | `140` | Positive integer. Soft limit in characters for an opening HTML tag, including indentation. Long values and conditional attribute groups stay intact. |
| `indent_width` | `2` | Integer from `1` to `64`. Spaces per level of HTML or Askama nesting. |
| `attribute_layout` | `"indented"` | `"indented"` starts each wrapped attribute on a new line one level deeper. `"aligned"` keeps the first attribute beside the tag name and lines up the rest beneath it. |
| `attribute_wrapping` | `"fit"` | `"fit"` rejoins multiline attribute groups that fit the width. `"preserve"` keeps previously wrapped groups multiline. Both can wrap long tags. |
| `closing_bracket_same_line` | `true` | `true` keeps the closing bracket on the final attribute line. `false` puts it on a separate line aligned with the opening tag. Applies only to wrapped tags. |
| `attribute_quotes` | `"avoid-escapes"` | `"avoid-escapes"` prefers double quotes and uses single quotes when that avoids escaping embedded double quotes. `"preserve"` keeps the original quotes. |
| `askama_tag_layout` | `"single-line"` | `"single-line"` joins line breaks between Askama tokens. `"preserve"` keeps existing multiline gaps. Both leave quoted literals intact. |
| `filter_spacing` | `"compact"` | `"compact"` omits spaces around filter pipes. `"spaced"` inserts one space on each side. |
| `named_argument_spacing` | `"spaced"` | `"spaced"` puts one space on each side of `=` in macro defaults and named arguments, as in `f(a = 1)`. `"compact"` omits them, as in `f(a=1)`. Assignments such as `{% let x = 1 %}` always keep their spaces. |

When an inline tag starts beyond the print width, wrapped attributes use the nesting level for indentation. Generated indentation is capped at 1,024 spaces to bound output growth on deeply nested input.

The CLI uses the nearest `stitchfmt.toml` starting in the template directory and searching up to the repository or filesystem root. For stdin, `--stdin-filepath` supplies the template path. Without it, discovery starts in the working directory. Use `--config PATH` to select one file explicitly for the whole invocation.

## CLI

Build with Rust 1.88 or later. Install from crates.io with `cargo install stitchfmt --locked` or from the repository root with `cargo install --path . --locked`.

- A file, `-` or `--stdin` writes formatted text to stdout. Pass `--stdin-filepath` to resolve project settings and show a useful path in errors.
- After `--`, all arguments are literal paths, including `-`.
- `--check` prints changed paths and exits with 1 if formatting differs. Success exits with 0. Errors exit with 2 and take priority over differences.
- `--write` stages each change in a temporary file beside the original. It rechecks all changed inputs before the first rename. Avoid concurrent edits during replacement. A failed rename can leave earlier files updated.
- Directories include nested `.html` files. Traversal skips symlinks, `.git`, `target` and `node_modules`. Pass other file types explicitly.
- `--syntax-only` invokes Askama's parser. Use `cargo check` in the application for Rust types, includes and project-specific checks.
- `--highlight` outputs a JSON array of tokens with `start`, `end` and `kind`. The start is inclusive and the end exclusive, measured in UTF-8 bytes. Highlighting works on incomplete input.

## Editor integration

[Editor setup](https://github.com/tweedegolf/stitchfmt/tree/main/editors) covers VS Code, Zed, Sublime Text, Vim, Neovim, Emacs, Helix and IntelliJ-based IDEs. All use the same Rust formatter and project settings.

For a buffer formatter, run `stitchfmt --stdin --stdin-filepath <path>`. Send the current UTF-8 buffer to stdin. The path supplies a location for settings and diagnostics, so the file need not exist. Omit `--stdin-filepath` and its argument for untitled buffers.

Apply stdout as the full replacement only on exit code 0 and only if the buffer is still current. On failure, keep the buffer and display stderr. Use `--write` only for integrations that operate on saved files.

## Library

`parse` returns the official Askama syntax tree. `validate`, `format`, `format_askama` and `highlight` accept in-memory templates. For custom formatting, pass `FormatOptions` to `format_with_options` or `format_askama`. The struct fields match the TOML keys and support the same defaults. `FormatOptions` implements `FromStr` for parsing TOML.

## Scope and safeguards

The formatter supports Askama's default delimiters. It checks Askama syntax before changes and compares parsed nodes after spacing edits. The formatter and highlighter share a set of winnow parser combinators that locate tokens and track their original byte ranges. Askama's own parser validates expressions and block structure. Highlighting also accepts unfinished tags so it can work while typing. The HTML pass uses quick-xml events over a copy with template bytes masked. It checks that the original sequence of formatted template tags survives layout.

HTML layout can change rendered whitespace. Use `--askama-only` when literal output must be exact. HTML mode preserves raw blocks, comments and the contents of `pre`, `textarea`, `script` and `style`. It does not evaluate conditions or implement browser error recovery for omitted closing tags.

## Development

### Where to change a rule

| Module | Responsibility |
| --- | --- |
| `config` | Formatting defaults, TOML overrides and validation of programmatic options |
| `tags` and `highlight` | Locate Askama tokens and assign editor categories, including in incomplete buffers |
| `format` | Space Askama expressions and check the result against the original syntax tree |
| `html` and `html/attributes` | Identify protected regions, group conditional attributes and wrap opening tags |
| `layout` | Track HTML and template nesting independently and verify that layout preserves template tags |
| `cli/args`, `cli/files` and `cli/mod` | Parse arguments, discover files and settings, then process a batch and commit staged writes |
| `editors/` | Editor setup, Vim command and VS Code formatting and highlighting adapter |

Each formatting pass uses byte offsets into its own input. After expression spacing changes the text, layout computes fresh offsets. Keep new spacing rules in the first pass and changes to literal whitespace in the second.

### Checks

Unit tests live beside the rules they exercise. The tests in `tests/` use the public API and the built CLI. The editor tests use the debug binary with an in-memory VS Code API and headless Vim.

```sh
cargo fmt --all --check
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo doc --locked --lib --no-deps --document-private-items
cargo build --locked
node --test editors/vscode/test/adapter.test.js
vim -Nu NONE -i NONE -n -es -S editors/vim/test.vim
ASKAMA_TEMPLATES=/path/to/templates cargo test --test corpus -- --ignored --nocapture
```

The last command checks both attribute layouts for stability on an optional local template directory without writing to it. Run `sh editors/vscode/test/run.sh` for a desktop extension-host test when VS Code is available. If you have cargo-llvm-cov installed, `cargo llvm-cov --locked --summary-only` measures Rust coverage.

CI runs the Rust and editor checks on pull requests and pushes to `main`. It also builds the packaged crate and runs the Rust tests on the minimum version declared in `Cargo.toml`. The external template corpus and desktop VS Code tests are local checks.

Dependabot checks Cargo dependencies and GitHub Actions weekly. The [seven-day cooldown](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference#cooldown) applies to routine version updates. Security updates remain eligible immediately.

## License

Available under the [MIT License](https://github.com/tweedegolf/stitchfmt/blob/main/LICENSE-MIT) or the [Apache License 2.0](https://github.com/tweedegolf/stitchfmt/blob/main/LICENSE-APACHE), at your option.
