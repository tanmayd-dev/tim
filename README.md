# tim

**`tim`** is a fast, compiled terminal text editor in Rust with **zero runtime config file parsing** — all options, keybindings, themes, LSP servers, formatters, and workflows are compiled directly into the binary, in the spirit of `dwm` and `twm`.

## Highlights

- **Zero Runtime Config Parsing:** No `init.lua` or `toml` parsing at startup. Edit [`src/config.rs`](src/config.rs) or [`src/theme.rs`](src/theme.rs) and rebuild with `./scripts/install.sh`.
- **Modal Vim Editing & Mini Modules:** Normal, Insert, Visual, Visual-Line, Visual-Block, Command, Search, Explorer, Picker, and Terminal modes; jump list (`<C-o>` / `<Tab>`); persistent undo tree (`~/.cache/tim/undodir`, `<leader>u`); `mini.pairs`, `mini.surround`, `mini.ai` text objects, `mini.splitjoin`, `mini.diff`, `mini.indentscope`, `mini.statusline`, and `which-key` (300ms).
- **Built-in Fuzzy Picker (`fzf-lua` style):** Live file search, `rg` live grep, buffers, git status, diagnostics, symbols, colorschemes, and notes with a live preview pane.
- **Built-in File Explorer (`:Ex` / `<leader>e`):** Navigate directories, create files/directories, copy, move/rename, delete, and jump back with `<C-o>`.
- **LSP & Formatting:** JSON-RPC 2.0 LSP client (`lua_ls`, `basedpyright`, `ruff`, `clangd`, `gopls`, `jdtls`, `rust-analyzer`) with diagnostics, completion, `gd`, `gr`, `K`, and format-on-save (`stylua`, `ruff`, `clang-format`, `gofmt`).
- **Integrated PTY Terminal:** `:terminal` / `:term` / `:t` or `<leader>tt` opens a live shell split.
- **Markdown Notes (`~/notes`):** `:NotesIndex` (`<leader>ni`), `:NotesToday` (`<leader>nd`), `<leader>nf`, `<leader>ng`, and `gf` on `[[wikilinks]]`.

---

## Repository Structure

```text
tim/
├── Cargo.toml
├── docs/
│   └── CONFIGURATION.md    # Compiled config reference
├── scripts/
│   └── install.sh          # Builds release binary & installs to ~/.local/bin/tim
└── src/
    ├── main.rs             # CLI & event loop
    ├── config.rs           # Compiled options, keymaps, LSPs, formatters, notes
    ├── theme.rs            # Compiled colorschemes (unokai default + 4 others)
    ├── term.rs             # Raw termios, double-buffered ANSI renderer, mouse, keys
    ├── buffer.rs           # Buffer, persistent UndoTree, marks, filetype detection
    ├── window.rs           # Split layout tree, tabs, scrolloff=999
    ├── editor.rs           # Modal editing, motions, operators, jumplist, mini.*
    ├── commands.rs         # Ex command parser & executor
    ├── picker.rs           # Fuzzy finder + live grep + preview
    ├── explorer.rs         # :Ex file explorer
    ├── lsp.rs              # JSON-RPC 2.0 LSP client
    ├── format.rs           # Formatters & refactoring
    ├── git.rs              # Git branch & diff signs
    ├── pty.rs              # Embedded PTY terminal
    ├── syntax.rs           # Built-in syntax highlighter
    └── ui.rs               # Statusline, signcolumn, pmenu, which-key, overlays
```

---

## Quick Start

```bash
./scripts/install.sh
```

This builds `target/release/tim` and installs it to `~/.local/bin/tim` (override with `PREFIX=/path`).

```bash
tim [file...]
```

---

## Keybindings (`<leader>` = `<Space>`)

| Key | Mode | Action |
|---|---|---|
| `<leader>ff` / `:FZF` | Normal | Find files |
| `<leader>fg` / `<leader>fw` | Normal | Live grep / grep word under cursor |
| `<leader>fb` / `<leader>fh` / `<leader>fr` | Normal | Buffers / help tags / resume picker |
| `<leader>fs` / `<leader>fc` | Normal | Git status / colorschemes |
| `<leader>fx` / `<leader>fX` / `<leader>ls` | Normal | Document / workspace diagnostics / symbols |
| `<leader>e` / `:Ex` | Normal | File explorer (`a`:file, `d`:dir, `c`:copy, `r`:move, `D`:del, `C-o`:back) |
| `<leader>tt` / `:term` | Normal | Open integrated terminal split (`Esc`/`C-\` to Normal, `i` to resume) |
| `<leader>sv` / `<leader>sh` | Normal | Vertical / horizontal split |
| `<C-h/j/k/l>` | Normal | Navigate splits |
| `<C-Up/Down/Left/Right>` | Normal | Resize splits |
| `<leader>bn` / `<leader>bp` / `<leader><Tab>` | Normal | Next/prev buffer / next tab |
| `<A-j>` / `<A-k>` | Normal/Visual | Move line or selection down / up |
| `<` / `>` | Visual | Indent and reselect (`<gv` / `>gv`) |
| `<leader>p` / `<leader>d` | Visual/Normal | Black-hole paste / delete |
| `<leader>c` | Normal | Clear search highlights |
| `<leader>cf` | Normal/Visual | Format buffer |
| `<leader>u` / `<leader>ud` | Normal | Toggle Undotree / toggle diagnostics |
| `<leader>pa` | Normal | Copy full file path to clipboard |
| `<leader>j` | Normal | Split/join arguments toggle |
| `<leader>ra` / `<leader>rd` / `<leader>rr` | Normal | Surround add / delete / replace |
| `<leader>ni` / `<leader>nd` / `<leader>nf` / `<leader>ng` | Normal | Notes index / today's diary / find / grep |
| `gd` / `gr` / `K` | Normal | Goto definition / references / hover |
| `<C-o>` / `<Tab>` | Normal | Jump back / forward in jumplist |

## Ex Commands

`:w`, `:wq`, `:q`, `:q!`, `:qall`, `:qa!`, `:e`, `:Ex`, `:E`, `:bnext`, `:bNext`, `:bprevious`, `:bdelete`, `:bdelete!`, `:bkill`, `:buffers`, `:buffer`, `:vsplit`, `:split`, `:resize`, `:vertical resize`, `:wincmd =`, `:tabnext`, `:tabnew`, `:terminal`, `:term`, `:t`, `:!cmd`, `:!!`, `:cd`, `:lcd`, `:pwd`, `:%s/...`, `:'<,'>s/...`, `:g/...`, `:read`, `:m`, `:set`, `:unset`, `:nohlsearch`, `:colorscheme`, `:FZF`, `:ConformInfo`, `:lsp restart`, `:undotree`, `:fold`, `:foldclose`, `:command`, `:checkhealth`, `:NotesIndex`, `:NotesToday`.

See [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for compile-time options, themes, LSP servers, and formatters.
