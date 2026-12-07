# Configuration Guide

Like `dwm` and `twm`, **`tim` does not parse any configuration files at runtime**. Every option, keybinding, theme, LSP server, formatter, and note directory is compiled directly into the `tim` binary.

To change your configuration:
1. Edit [`src/config.rs`](../src/config.rs) or [`src/theme.rs`](../src/theme.rs).
2. Recompile and install:
   ```bash
   ./scripts/install.sh
   ```

---

## Compiled Options (`src/config.rs`)

| Option | Compiled Default | Runtime Toggle |
|---|---|---|
| `LEADER` | `' '` (`<Space>`) | — |
| `termguicolors` | `true` | `:set termguicolors` / `notermguicolors` |
| `number` / `relativenumber` | `false` / `false` | `:set nu` / `nonu` / `rnu` / `nornu` |
| `signcolumn` | `true` | — |
| `scrolloff` | `999` (centered cursor) | — |
| `wrap` | `false` | `:set wrap` / `nowrap` |
| `tabstop` / `shiftwidth` | `2` / `2` (`expandtab = true`) | — |
| `ignorecase` / `smartcase` | `true` / `true` | `:set ic` / `noic` |
| `hlsearch` / `incsearch` | `true` / `true` | `:set hls` / `nohls`, `<leader>c` |
| `autocomplete` | `true` (150ms delay) | `<C-Space>` manual trigger |
| `undofile` | `true` (`~/.cache/tim/undodir`) | — |
| `splitbelow` / `splitright` | `true` / `true` | — |
| `wildmenu` | `true` | `<Tab>` in `:` cmdline |
| `format_on_save` | `true` (500ms timeout) | `<leader>cf` manual format |
| `trim_trailing_whitespace` | `true` (skips `markdown`, `diff`) | — |
| `which_key_delay_ms` | `300` | — |

---

## Colorschemes (`src/theme.rs`)

Default: **`unokai`** (exact Neovim RGB palette).

Built-in themes selectable via `:colorscheme <name>` or `<leader>fc`:
- `unokai`
- `habamax`
- `blue`
- `catppuccin`
- `gruvbox`

---

## LSP Servers & Formatters (`src/config.rs`)

`tim` resolves binaries from `$PATH` and falls back to `~/.local/share/nvim/mason/bin`.

### LSP (`LSP_SERVERS`)
- `lua_ls` (`lua-language-server`) — `lua`
- `basedpyright` (`basedpyright-langserver --stdio`) — `python`
- `ruff` (`ruff server`) — `python`
- `clangd` (`clangd`) — `c`, `cpp`
- `gopls` (`gopls`) — `go`, `gomod`
- `jdtls` (`jdtls`) — `java`
- `rust_analyzer` (`rust-analyzer`) — `rust`

### Formatters (`FORMATTERS`)
- `lua` → `stylua -`
- `python` → `ruff format -`
- `c` / `cpp` → `clang-format`
- `go` → `gofmt`
