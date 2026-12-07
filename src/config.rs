//! Compile-time configuration for `tim`.
//!
//! Like `dwm`/`twm`, all options, keybindings, colorschemes, LSP servers,
//! formatters, notes paths, and which-key groups are compiled directly into
//! the binary. There is no runtime config file parsing.

pub const LEADER: char = ' ';

/// Default editor options (mirrors `lua/config/options.lua`).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Options {
    pub termguicolors: bool,
    pub number: bool,
    pub relativenumber: bool,
    pub signcolumn: bool,
    pub scrolloff: usize,
    pub wrap: bool,
    pub showmatch: bool,
    pub cmdheight: usize,
    pub showmode: bool,
    pub pumheight: usize,

    pub expandtab: bool,
    pub smartindent: bool,
    pub autoindent: bool,
    pub tabstop: usize,
    pub shiftwidth: usize,
    pub softtabstop: usize,

    pub ignorecase: bool,
    pub smartcase: bool,
    pub hlsearch: bool,
    pub incsearch: bool,

    pub autocomplete: bool,
    pub autocompletedelay_ms: u64,

    pub undofile: bool,
    pub autoread: bool,

    pub updatetime_ms: u64,
    pub timeoutlen_ms: u64,
    pub splitbelow: bool,
    pub splitright: bool,
    pub wildmenu: bool,

    pub mouse: bool,
    pub diagnostics_enabled: bool,
    pub format_on_save: bool,
    pub format_timeout_ms: u64,
    pub trim_trailing_whitespace: bool,
    pub highlight_on_yank_ms: u64,
    pub indentscope_symbol: char,
    pub which_key_delay_ms: u64,
    pub iskeyword: &'static str,
    pub columns_override: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            termguicolors: true,
            number: false,
            relativenumber: false,
            signcolumn: true,
            scrolloff: 999,
            wrap: false,
            showmatch: true,
            cmdheight: 1,
            showmode: true,
            pumheight: 10,

            expandtab: true,
            smartindent: true,
            autoindent: true,
            tabstop: 2,
            shiftwidth: 2,
            softtabstop: 2,

            ignorecase: true,
            smartcase: true,
            hlsearch: true,
            incsearch: true,

            autocomplete: true,
            autocompletedelay_ms: 150,

            undofile: true,
            autoread: true,

            updatetime_ms: 250,
            timeoutlen_ms: 300,
            splitbelow: true,
            splitright: true,
            wildmenu: true,

            mouse: true,
            diagnostics_enabled: true,
            format_on_save: true,
            format_timeout_ms: 500,
            trim_trailing_whitespace: true,
            highlight_on_yank_ms: 150,
            indentscope_symbol: '│',
            which_key_delay_ms: 300,
            iskeyword: "@,48-57,_,192-255",
            columns_override: None,
        }
    }
}

pub const DEFAULT_COLORSCHEME: &str = "unokai";

pub const NOTES_DIR_REL: &str = "notes";
pub const DIARY_DIR_REL: &str = "notes/diary";
pub const UNDO_DIR_REL: &str = ".cache/tim/undodir";
pub const STATE_DIR_REL: &str = ".local/state/tim";

/// Compiled-in which-key group labels (mirrors `lua/plugins/editor.lua`).
pub const WHICH_KEY_GROUPS: &[(&str, &str)] = &[
    ("<leader>f", "Find (fzf)"),
    ("<leader>b", "Buffer"),
    ("<leader>c", "Code / Clear"),
    ("<leader>l", "LSP"),
    ("<leader>n", "Notes"),
    ("<leader>s", "Split"),
    ("<leader>r", "Surround"),
    ("<leader>u", "UI / Toggle"),
    ("<leader>x", "Refactor"),
];

/// Compiled-in keybinding descriptions for which-key & help.
pub const WHICH_KEY_ITEMS: &[(&str, &str)] = &[
    ("<leader>c", "Clear search highlights"),
    ("<leader>ca", "LSP Code Action"),
    ("<leader>cd", "Line Diagnostics"),
    ("<leader>cf", "Format buffer"),
    ("<leader>rn", "LSP Rename symbol"),
    ("<leader>d", "Delete without yanking"),
    ("<leader>p", "Paste without yanking"),
    ("<leader>bn", "Next buffer"),
    ("<leader>bp", "Previous buffer"),
    ("<leader><tab>", "Next tab"),
    ("<leader>sv", "Split window vertically"),
    ("<leader>sh", "Split window horizontally"),
    ("<leader>e", "Open file explorer"),
    ("<leader>tt", "Open integrated terminal"),
    ("<leader>pa", "Copy full file path"),
    ("<leader>ud", "Toggle diagnostics"),
    ("<leader>u", "Toggle Undotree"),
    ("<leader>j", "Split/Join toggle"),
    ("<leader>ff", "Find Files"),
    ("<leader>fg", "Live Grep"),
    ("<leader>fw", "Grep Word Under Cursor"),
    ("<leader>fb", "Buffers"),
    ("<leader>fh", "Help Tags"),
    ("<leader>fr", "Resume Last Picker"),
    ("<leader>fs", "Git Status"),
    ("<leader>fx", "Document Diagnostics"),
    ("<leader>fX", "Workspace Diagnostics"),
    ("<leader>fc", "FZF Colorschemes"),
    ("<leader>ls", "Document Symbols"),
    ("<leader>ni", "Notes index"),
    ("<leader>nd", "Today's diary"),
    ("<leader>nf", "Find notes"),
    ("<leader>ng", "Grep notes"),
    ("<leader>ra", "Surround add"),
    ("<leader>rd", "Surround delete"),
    ("<leader>rf", "Surround find right"),
    ("<leader>rF", "Surround find left"),
    ("<leader>rh", "Surround highlight"),
    ("<leader>rr", "Surround replace"),
    ("<leader>xf", "Extract Function"),
    ("<leader>xv", "Extract Variable"),
    ("<leader>xi", "Inline Variable"),
    ("<leader>xx", "Refactor menu"),
];

/// LSP server definition compiled into binary (mirrors `lua/plugins/lsp.lua`).
#[derive(Debug, Clone, Copy)]
pub struct LspServerConfig {
    pub name: &'static str,
    pub binary: &'static str,
    pub args: &'static [&'static str],
    pub filetypes: &'static [&'static str],
    pub root_markers: &'static [&'static str],
}

pub const LSP_SERVERS: &[LspServerConfig] = &[
    LspServerConfig {
        name: "lua_ls",
        binary: "lua-language-server",
        args: &[],
        filetypes: &["lua"],
        root_markers: &[".luarc.json", ".luarc.jsonc", ".git"],
    },
    LspServerConfig {
        name: "basedpyright",
        binary: "basedpyright-langserver",
        args: &["--stdio"],
        filetypes: &["python"],
        root_markers: &["pyproject.toml", "setup.py", "requirements.txt", ".git"],
    },
    LspServerConfig {
        name: "ruff",
        binary: "ruff",
        args: &["server"],
        filetypes: &["python"],
        root_markers: &["pyproject.toml", "ruff.toml", ".git"],
    },
    LspServerConfig {
        name: "clangd",
        binary: "clangd",
        args: &[],
        filetypes: &["c", "cpp"],
        root_markers: &["compile_commands.json", ".clangd", ".git"],
    },
    LspServerConfig {
        name: "gopls",
        binary: "gopls",
        args: &[],
        filetypes: &["go", "gomod"],
        root_markers: &["go.work", "go.mod", ".git"],
    },
    LspServerConfig {
        name: "jdtls",
        binary: "jdtls",
        args: &[],
        filetypes: &["java"],
        root_markers: &["pom.xml", "build.gradle", ".git"],
    },
    LspServerConfig {
        name: "rust_analyzer",
        binary: "rust-analyzer",
        args: &[],
        filetypes: &["rust"],
        root_markers: &["Cargo.toml", ".git"],
    },
];

/// Formatter definition compiled into binary (mirrors `conform.nvim` in `lsp.lua`).
#[derive(Debug, Clone, Copy)]
pub struct FormatterConfig {
    pub filetype: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
}

pub const FORMATTERS: &[FormatterConfig] = &[
    FormatterConfig {
        filetype: "lua",
        command: "stylua",
        args: &["-"],
    },
    FormatterConfig {
        filetype: "python",
        command: "ruff",
        args: &["format", "-"],
    },
    FormatterConfig {
        filetype: "c",
        command: "clang-format",
        args: &[],
    },
    FormatterConfig {
        filetype: "cpp",
        command: "clang-format",
        args: &[],
    },
    FormatterConfig {
        filetype: "go",
        command: "gofmt",
        args: &[],
    },
];

/// Mason bin directory fallback so installed LSPs/formatters are found even if not in PATH.
pub const MASON_BIN_REL: &str = ".local/share/nvim/mason/bin";

/// Filetypes where trailing whitespace is NOT trimmed on save.
pub const TRIM_SKIP_FILETYPES: &[&str] = &["markdown", "diff"];

/// Mini.pairs auto-closing pairs.
pub const AUTO_PAIRS: &[(char, char)] = &[
    ('(', ')'),
    ('[', ']'),
    ('{', '}'),
    ('"', '"'),
    ('\'', '\''),
    ('`', '`'),
];
