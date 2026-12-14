# Editor setup

Install with `cargo install stitchfmt --locked` or from the repository root with `cargo install --path . --locked`. Make sure the editor can find it on its PATH. GUI applications may need the absolute executable path.

[VS Code](#vs-code) · [Zed](#zed) · [Sublime Text](#sublime-text) · [Vim](#vim) · [Neovim](#neovim) · [Emacs](#emacs) · [Helix](#helix) · [IntelliJ and JetBrains IDEs](#intellij-and-jetbrains-ides)

All integrations use the [same formatting options](../README.md#formatting-options). Keep those settings in `stitchfmt.toml`. The [buffer interface](../README.md#editor-integration) works with unsaved edits. The JetBrains external tool below formats saved files.

Use manual formatting first in projects that mix ordinary HTML and Askama. An HTML-wide rule affects every file the editor identifies as HTML within its scope. Enable automatic formatting only where that is intended.

## VS Code

The [Stitchfmt extension](vscode/) provides document formatting and Askama semantic highlighting over HTML. It needs no npm dependencies or build step.

- From the repository root, launch `code --extensionDevelopmentPath="$PWD/editors/vscode"` to try it.
- For a local installation, copy `editors/vscode` to `~/.vscode/extensions/local.stitchfmt-0.1.0` and reload VS Code. Set `stitchfmt.executable` in user settings if the command is outside PATH.
- Select **Askama HTML** in the language picker and run **Format Document**. The extension recognizes `.askama` and `.askama.html`. Use `files.associations` to assign selected HTML paths to `askama`.
- For automatic formatting, enable `editor.formatOnSave` for the `askama` language.

## Zed

Enable [HTML support](https://zed.dev/docs/languages/html). Merge the following [external formatter](https://zed.dev/docs/reference/all-settings#formatter) into the project's `.zed/settings.json`. Run **Format** in an HTML buffer. Change `format_on_save` to `"on"` to format all HTML in this project on save.

```json
{
  "languages": {
    "HTML": {
      "formatter": {
        "external": {
          "command": "stitchfmt",
          "arguments": ["--stdin", "--stdin-filepath", "{buffer_path}"]
        }
      },
      "format_on_save": "off"
    }
  }
}
```

## Sublime Text

Install [Fmt](https://packages.sublimetext.com/packages/Fmt) using Package Control. Merge the following into the `settings` object of the project's `.sublime-project` file. Keep any existing rules. The [file variable](https://www.sublimetext.com/docs/build_systems.html#variables) passes the template path as one argument.

```json
{
  "Fmt": {
    "rules": [
      {
        "selector": "text.html",
        "cmd": ["stitchfmt", "--stdin", "--stdin-filepath", "$file"],
        "format_on_save": false
      }
    ]
  }
}
```

Run **Fmt: Format Buffer** from the command palette. If a separate Askama syntax is active, use **Tools → Developer → Show Scope Name** to find its selector. Set `format_on_save` to `true` for automatic formatting.

## Vim

Copy [stitchfmt.vim](vim/stitchfmt.vim) into `~/.vim/plugin/` and restart Vim. Run `:Stitchfmt` in a template buffer. The command checks the [process status](https://vimhelp.org/eval.txt.html#v%3Ashell_error) before changing any lines and keeps the file on disk untouched.

To format only `.askama.html` files on save, add this to your vimrc.

```vim
augroup stitchfmt
  autocmd!
  autocmd BufWritePre *.askama.html Stitchfmt
augroup END
```

## Neovim

Install [conform.nvim](https://github.com/stevearc/conform.nvim#customizing-formatters). Add this after your existing Conform setup in `init.lua`. Run `:Stitchfmt` to format the current buffer without replacing your general HTML formatter.

```lua
local conform = require("conform")
conform.formatters.stitchfmt = {
  command = "stitchfmt",
  args = { "--stdin", "--stdin-filepath", "$FILENAME" },
  stdin = true,
}

-- Select only Stitchfmt for this invocation.
vim.api.nvim_create_user_command("Stitchfmt", function()
  conform.format({ formatters = { "stitchfmt" } })
end, {})
```

To format on save, add the same `BufWritePre` rule as for Vim to your Neovim configuration, using `vim.cmd` for Vimscript in Lua.

## Emacs

Install [reformatter.el](https://github.com/purcell/emacs-reformatter) and add this to your init file. The arguments are evaluated for the current buffer, so untitled buffers also work.

```elisp
(require 'reformatter)
(reformatter-define stitchfmt
  :program "stitchfmt"
  :args (if buffer-file-name
            (list "--stdin" "--stdin-filepath" buffer-file-name)
          '("--stdin")))
```

Run `M-x stitchfmt-buffer` to format once or `M-x stitchfmt-on-save-mode` to toggle formatting for that buffer.

## Helix

Merge this [language configuration](https://docs.helix-editor.com/languages.html#configuring-the-formatter-command) into the project's `.helix/languages.toml`. Use `:format` in an HTML buffer. Set `auto-format` to `true` for formatting on save.

```toml
[[language]]
name = "html"
formatter = { command = "stitchfmt", args = ["--stdin", "--stdin-filepath", "%{buffer_name}"] }
auto-format = false
```

Helix passes a [relative buffer path](https://docs.helix-editor.com/command-line.html#expansions). If your version lacks formatter argument expansion, use only `--stdin` and start Helix in the directory containing `stitchfmt.toml`.

## IntelliJ and JetBrains IDEs

In **Settings → Tools → External Tools**, add a [local external tool](https://www.jetbrains.com/help/idea/settings-tools-external-tools.html).

| Field | Value |
| --- | --- |
| Name | Stitchfmt |
| Program | Absolute path to the `stitchfmt` executable |
| Arguments | `--write "$FilePath$"` |
| Working directory | `$FileDir$` |
| Synchronize files after execution | Enabled |

Save the template first, then run **Tools → External Tools → Stitchfmt**. The IDE reloads the file after the CLI finishes. You can assign a keyboard shortcut to the external tool. For automatic formatting, use a [File Watcher](https://www.jetbrains.com/help/idea/using-file-watchers.html) scoped to the project's template directories and disable triggering on external changes to avoid repeated runs.
