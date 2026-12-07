//! Compiled-in colorschemes (default: `unokai`, exact Neovim RGB palette).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn from_u32(v: u32) -> Self {
        Self(((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub reverse: bool,
    pub italic: bool,
}

impl Style {
    pub const fn new(fg: Option<Rgb>, bg: Option<Rgb>) -> Self {
        Self {
            fg,
            bg,
            bold: false,
            reverse: false,
            italic: false,
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn reverse(mut self) -> Self {
        self.reverse = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub normal: Style,
    pub comment: Style,
    pub constant: Style,
    pub string: Style,
    pub identifier: Style,
    pub function: Style,
    pub statement: Style,
    pub keyword: Style,
    pub typ: Style,
    pub special: Style,
    pub visual: Style,
    pub search: Style,
    pub incsearch: Style,
    pub statusline: Style,
    pub statusline_nc: Style,
    pub pmenu: Style,
    pub pmenu_sel: Style,
    pub sign_column: Style,
    pub line_nr: Style,
    pub cursor_line_nr: Style,
    pub diag_error: Style,
    pub diag_warn: Style,
    pub diag_info: Style,
    pub diag_hint: Style,
    pub added: Style,
    pub changed: Style,
    pub removed: Style,
    pub match_paren: Style,
    pub indent_scope: Style,
    pub yank_highlight: Style,
    pub float_bg: Style,
    pub float_border: Style,
}

const UNOKAI_BG: Rgb = Rgb::from_u32(0x282923); // 2631971
const UNOKAI_FG: Rgb = Rgb::from_u32(0xf8f8f2); // 16316658

pub const UNOKAI: Theme = Theme {
    name: "unokai",
    normal: Style::new(Some(UNOKAI_FG), Some(UNOKAI_BG)),
    comment: Style::new(Some(Rgb::from_u32(0x74705d)), None).italic(),
    constant: Style::new(Some(Rgb::from_u32(0xae81ff)), None),
    string: Style::new(Some(Rgb::from_u32(0xe6db74)), None),
    identifier: Style::new(Some(Rgb::from_u32(0x66d9ef)), None),
    function: Style::new(Some(Rgb::from_u32(0xa6e22e)), None),
    statement: Style::new(Some(Rgb::from_u32(0xf92672)), None).bold(),
    keyword: Style::new(Some(Rgb::from_u32(0xf92672)), None).bold(),
    typ: Style::new(Some(Rgb::from_u32(0xfd971f)), None).bold(),
    special: Style::new(Some(Rgb::from_u32(0x80bd95)), None),
    visual: Style::new(Some(Rgb::from_u32(0xa1efd4)), Some(UNOKAI_BG)).reverse(),
    search: Style::new(Some(Rgb::from_u32(0x66d9ef)), Some(UNOKAI_BG)).reverse(),
    incsearch: Style::new(Some(Rgb::from_u32(0xffb56f)), Some(UNOKAI_BG)).reverse(),
    statusline: Style::new(Some(UNOKAI_BG), Some(Rgb::from_u32(0xbababa))),
    statusline_nc: Style::new(Some(Rgb::from_u32(0x9e9e9e)), Some(Rgb::from_u32(0x3a3b34))),
    pmenu: Style::new(Some(UNOKAI_FG), Some(Rgb::from_u32(0x585858))),
    pmenu_sel: Style::new(Some(Rgb::from_u32(0x1c1c1c)), Some(Rgb::from_u32(0x8a8a8a))).bold(),
    sign_column: Style::new(Some(Rgb::from_u32(0x74705d)), Some(UNOKAI_BG)),
    line_nr: Style::new(Some(Rgb::from_u32(0x74705d)), Some(UNOKAI_BG)),
    cursor_line_nr: Style::new(Some(Rgb::from_u32(0xe6db74)), Some(UNOKAI_BG)).bold(),
    diag_error: Style::new(Some(Rgb::from_u32(0xff0000)), None),
    diag_warn: Style::new(Some(Rgb::from_u32(0xffa500)), None),
    diag_info: Style::new(Some(Rgb::from_u32(0xadd8e6)), None),
    diag_hint: Style::new(Some(Rgb::from_u32(0xd3d3d3)), None),
    added: Style::new(Some(Rgb::from_u32(0x5fd75f)), None),
    changed: Style::new(Some(Rgb::from_u32(0xffb56f)), None),
    removed: Style::new(Some(Rgb::from_u32(0xd75f5f)), None),
    match_paren: Style::new(Some(Rgb::from_u32(0xfd971f)), None).bold(),
    indent_scope: Style::new(Some(Rgb::from_u32(0x52544a)), None),
    yank_highlight: Style::new(Some(UNOKAI_BG), Some(Rgb::from_u32(0xe6db74))),
    float_bg: Style::new(Some(UNOKAI_FG), Some(Rgb::from_u32(0x1f201b))),
    float_border: Style::new(Some(Rgb::from_u32(0x66d9ef)), Some(Rgb::from_u32(0x1f201b))),
};

pub const HABAMAX: Theme = Theme {
    name: "habamax",
    normal: Style::new(Some(Rgb(0xbc, 0xbc, 0xbc)), Some(Rgb(0x1c, 0x1c, 0x1c))),
    comment: Style::new(Some(Rgb(0x76, 0x76, 0x76)), None).italic(),
    constant: Style::new(Some(Rgb(0xd7, 0x87, 0x5f)), None),
    string: Style::new(Some(Rgb(0x87, 0xaf, 0x87)), None),
    identifier: Style::new(Some(Rgb(0x87, 0xaf, 0xd7)), None),
    function: Style::new(Some(Rgb(0xaf, 0xaf, 0xd7)), None),
    statement: Style::new(Some(Rgb(0xaf, 0x87, 0xaf)), None).bold(),
    keyword: Style::new(Some(Rgb(0xaf, 0x87, 0xaf)), None).bold(),
    typ: Style::new(Some(Rgb(0x87, 0xaf, 0xaf)), None).bold(),
    special: Style::new(Some(Rgb(0xd7, 0xaf, 0x87)), None),
    visual: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0x87, 0xaf, 0xd7))),
    search: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0xd7, 0xaf, 0x5f))),
    incsearch: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0xff, 0xaf, 0x5f))),
    statusline: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0x9e, 0x9e, 0x9e))),
    statusline_nc: Style::new(Some(Rgb(0x76, 0x76, 0x76)), Some(Rgb(0x30, 0x30, 0x30))),
    pmenu: Style::new(Some(Rgb(0xbc, 0xbc, 0xbc)), Some(Rgb(0x30, 0x30, 0x30))),
    pmenu_sel: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0x87, 0xaf, 0x87))).bold(),
    sign_column: Style::new(Some(Rgb(0x76, 0x76, 0x76)), Some(Rgb(0x1c, 0x1c, 0x1c))),
    line_nr: Style::new(Some(Rgb(0x62, 0x62, 0x62)), Some(Rgb(0x1c, 0x1c, 0x1c))),
    cursor_line_nr: Style::new(Some(Rgb(0xd7, 0xaf, 0x5f)), Some(Rgb(0x1c, 0x1c, 0x1c))).bold(),
    diag_error: Style::new(Some(Rgb(0xd7, 0x5f, 0x5f)), None),
    diag_warn: Style::new(Some(Rgb(0xd7, 0xaf, 0x5f)), None),
    diag_info: Style::new(Some(Rgb(0x87, 0xaf, 0xd7)), None),
    diag_hint: Style::new(Some(Rgb(0x87, 0xaf, 0xaf)), None),
    added: Style::new(Some(Rgb(0x87, 0xaf, 0x87)), None),
    changed: Style::new(Some(Rgb(0xd7, 0xaf, 0x5f)), None),
    removed: Style::new(Some(Rgb(0xd7, 0x5f, 0x5f)), None),
    match_paren: Style::new(Some(Rgb(0xd7, 0xaf, 0x5f)), None).bold(),
    indent_scope: Style::new(Some(Rgb(0x44, 0x44, 0x44)), None),
    yank_highlight: Style::new(Some(Rgb(0x1c, 0x1c, 0x1c)), Some(Rgb(0xd7, 0xaf, 0x5f))),
    float_bg: Style::new(Some(Rgb(0xbc, 0xbc, 0xbc)), Some(Rgb(0x26, 0x26, 0x26))),
    float_border: Style::new(Some(Rgb(0x87, 0xaf, 0xd7)), Some(Rgb(0x26, 0x26, 0x26))),
};

pub const BLUE: Theme = Theme {
    name: "blue",
    normal: Style::new(Some(Rgb(0xff, 0xff, 0xff)), Some(Rgb(0x00, 0x00, 0x80))),
    comment: Style::new(Some(Rgb(0x00, 0xff, 0xff)), None),
    constant: Style::new(Some(Rgb(0xff, 0x80, 0xff)), None),
    string: Style::new(Some(Rgb(0xff, 0xff, 0x00)), None),
    identifier: Style::new(Some(Rgb(0x00, 0xff, 0xff)), None),
    function: Style::new(Some(Rgb(0x00, 0xff, 0x00)), None),
    statement: Style::new(Some(Rgb(0xff, 0xff, 0x00)), None).bold(),
    keyword: Style::new(Some(Rgb(0xff, 0xff, 0x00)), None).bold(),
    typ: Style::new(Some(Rgb(0x00, 0xff, 0x00)), None).bold(),
    special: Style::new(Some(Rgb(0xff, 0x80, 0x80)), None),
    visual: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0xff, 0xff, 0xff))),
    search: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0xff, 0xff, 0x00))),
    incsearch: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0x00, 0xff, 0xff))),
    statusline: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0xc0, 0xc0, 0xc0))),
    statusline_nc: Style::new(Some(Rgb(0xc0, 0xc0, 0xc0)), Some(Rgb(0x00, 0x00, 0x5f))),
    pmenu: Style::new(Some(Rgb(0xff, 0xff, 0xff)), Some(Rgb(0x00, 0x00, 0xaf))),
    pmenu_sel: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0xff, 0xff, 0x00))).bold(),
    sign_column: Style::new(Some(Rgb(0x80, 0x80, 0xff)), Some(Rgb(0x00, 0x00, 0x80))),
    line_nr: Style::new(Some(Rgb(0xff, 0xff, 0x00)), Some(Rgb(0x00, 0x00, 0x80))),
    cursor_line_nr: Style::new(Some(Rgb(0xff, 0xff, 0xff)), Some(Rgb(0x00, 0x00, 0x80))).bold(),
    diag_error: Style::new(Some(Rgb(0xff, 0x55, 0x55)), None),
    diag_warn: Style::new(Some(Rgb(0xff, 0xff, 0x00)), None),
    diag_info: Style::new(Some(Rgb(0x00, 0xff, 0xff)), None),
    diag_hint: Style::new(Some(Rgb(0xc0, 0xc0, 0xc0)), None),
    added: Style::new(Some(Rgb(0x00, 0xff, 0x00)), None),
    changed: Style::new(Some(Rgb(0xff, 0xff, 0x00)), None),
    removed: Style::new(Some(Rgb(0xff, 0x55, 0x55)), None),
    match_paren: Style::new(Some(Rgb(0x00, 0xff, 0xff)), None).bold(),
    indent_scope: Style::new(Some(Rgb(0x40, 0x40, 0xc0)), None),
    yank_highlight: Style::new(Some(Rgb(0x00, 0x00, 0x80)), Some(Rgb(0xff, 0xff, 0x00))),
    float_bg: Style::new(Some(Rgb(0xff, 0xff, 0xff)), Some(Rgb(0x00, 0x00, 0x5f))),
    float_border: Style::new(Some(Rgb(0x00, 0xff, 0xff)), Some(Rgb(0x00, 0x00, 0x5f))),
};

pub const CATPPUCCIN: Theme = Theme {
    name: "catppuccin",
    normal: Style::new(Some(Rgb(0xcd, 0xd6, 0xf4)), Some(Rgb(0x1e, 0x1e, 0x2e))),
    comment: Style::new(Some(Rgb(0x6c, 0x70, 0x86)), None).italic(),
    constant: Style::new(Some(Rgb(0xfa, 0xb3, 0x87)), None),
    string: Style::new(Some(Rgb(0xa6, 0xe3, 0xa1)), None),
    identifier: Style::new(Some(Rgb(0x89, 0xdc, 0xeb)), None),
    function: Style::new(Some(Rgb(0x89, 0xb4, 0xfa)), None),
    statement: Style::new(Some(Rgb(0xcb, 0xa6, 0xf7)), None).bold(),
    keyword: Style::new(Some(Rgb(0xcb, 0xa6, 0xf7)), None).bold(),
    typ: Style::new(Some(Rgb(0xf9, 0xe2, 0xaf)), None).bold(),
    special: Style::new(Some(Rgb(0xf5, 0xc2, 0xe7)), None),
    visual: Style::new(Some(Rgb(0x1e, 0x1e, 0x2e)), Some(Rgb(0x89, 0xb4, 0xfa))),
    search: Style::new(Some(Rgb(0x1e, 0x1e, 0x2e)), Some(Rgb(0x94, 0xe2, 0xd5))),
    incsearch: Style::new(Some(Rgb(0x1e, 0x1e, 0x2e)), Some(Rgb(0xfa, 0xb3, 0x87))),
    statusline: Style::new(Some(Rgb(0xcd, 0xd6, 0xf4)), Some(Rgb(0x31, 0x32, 0x44))),
    statusline_nc: Style::new(Some(Rgb(0x6c, 0x70, 0x86)), Some(Rgb(0x18, 0x18, 0x25))),
    pmenu: Style::new(Some(Rgb(0xcd, 0xd6, 0xf4)), Some(Rgb(0x31, 0x32, 0x44))),
    pmenu_sel: Style::new(Some(Rgb(0x1e, 0x1e, 0x2e)), Some(Rgb(0x89, 0xb4, 0xfa))).bold(),
    sign_column: Style::new(Some(Rgb(0x6c, 0x70, 0x86)), Some(Rgb(0x1e, 0x1e, 0x2e))),
    line_nr: Style::new(Some(Rgb(0x6c, 0x70, 0x86)), Some(Rgb(0x1e, 0x1e, 0x2e))),
    cursor_line_nr: Style::new(Some(Rgb(0xb4, 0xbe, 0xfe)), Some(Rgb(0x1e, 0x1e, 0x2e))).bold(),
    diag_error: Style::new(Some(Rgb(0xf3, 0x8b, 0xa8)), None),
    diag_warn: Style::new(Some(Rgb(0xf9, 0xe2, 0xaf)), None),
    diag_info: Style::new(Some(Rgb(0x89, 0xdc, 0xeb)), None),
    diag_hint: Style::new(Some(Rgb(0x94, 0xe2, 0xd5)), None),
    added: Style::new(Some(Rgb(0xa6, 0xe3, 0xa1)), None),
    changed: Style::new(Some(Rgb(0xf9, 0xe2, 0xaf)), None),
    removed: Style::new(Some(Rgb(0xf3, 0x8b, 0xa8)), None),
    match_paren: Style::new(Some(Rgb(0xfa, 0xb3, 0x87)), None).bold(),
    indent_scope: Style::new(Some(Rgb(0x45, 0x47, 0x5a)), None),
    yank_highlight: Style::new(Some(Rgb(0x1e, 0x1e, 0x2e)), Some(Rgb(0xf9, 0xe2, 0xaf))),
    float_bg: Style::new(Some(Rgb(0xcd, 0xd6, 0xf4)), Some(Rgb(0x18, 0x18, 0x25))),
    float_border: Style::new(Some(Rgb(0x89, 0xb4, 0xfa)), Some(Rgb(0x18, 0x18, 0x25))),
};

pub const GRUVBOX: Theme = Theme {
    name: "gruvbox",
    normal: Style::new(Some(Rgb(0xeb, 0xdb, 0xb2)), Some(Rgb(0x28, 0x28, 0x28))),
    comment: Style::new(Some(Rgb(0x92, 0x83, 0x74)), None).italic(),
    constant: Style::new(Some(Rgb(0xd3, 0x86, 0x9b)), None),
    string: Style::new(Some(Rgb(0xb8, 0xbb, 0x26)), None),
    identifier: Style::new(Some(Rgb(0x83, 0xa5, 0x98)), None),
    function: Style::new(Some(Rgb(0xb8, 0xbb, 0x26)), None),
    statement: Style::new(Some(Rgb(0xfb, 0x49, 0x34)), None).bold(),
    keyword: Style::new(Some(Rgb(0xfb, 0x49, 0x34)), None).bold(),
    typ: Style::new(Some(Rgb(0xfa, 0xbd, 0x2f)), None).bold(),
    special: Style::new(Some(Rgb(0xfe, 0x80, 0x19)), None),
    visual: Style::new(Some(Rgb(0x28, 0x28, 0x28)), Some(Rgb(0x66, 0x5c, 0x54))),
    search: Style::new(Some(Rgb(0x28, 0x28, 0x28)), Some(Rgb(0xfa, 0xbd, 0x2f))),
    incsearch: Style::new(Some(Rgb(0x28, 0x28, 0x28)), Some(Rgb(0xfe, 0x80, 0x19))),
    statusline: Style::new(Some(Rgb(0xeb, 0xdb, 0xb2)), Some(Rgb(0x50, 0x49, 0x45))),
    statusline_nc: Style::new(Some(Rgb(0xa8, 0x99, 0x84)), Some(Rgb(0x3c, 0x38, 0x36))),
    pmenu: Style::new(Some(Rgb(0xeb, 0xdb, 0xb2)), Some(Rgb(0x3c, 0x38, 0x36))),
    pmenu_sel: Style::new(Some(Rgb(0x28, 0x28, 0x28)), Some(Rgb(0x83, 0xa5, 0x98))).bold(),
    sign_column: Style::new(Some(Rgb(0x92, 0x83, 0x74)), Some(Rgb(0x28, 0x28, 0x28))),
    line_nr: Style::new(Some(Rgb(0x7c, 0x6f, 0x64)), Some(Rgb(0x28, 0x28, 0x28))),
    cursor_line_nr: Style::new(Some(Rgb(0xfa, 0xbd, 0x2f)), Some(Rgb(0x28, 0x28, 0x28))).bold(),
    diag_error: Style::new(Some(Rgb(0xfb, 0x49, 0x34)), None),
    diag_warn: Style::new(Some(Rgb(0xfa, 0xbd, 0x2f)), None),
    diag_info: Style::new(Some(Rgb(0x83, 0xa5, 0x98)), None),
    diag_hint: Style::new(Some(Rgb(0x8e, 0xc0, 0x7c)), None),
    added: Style::new(Some(Rgb(0xb8, 0xbb, 0x26)), None),
    changed: Style::new(Some(Rgb(0xfa, 0xbd, 0x2f)), None),
    removed: Style::new(Some(Rgb(0xfb, 0x49, 0x34)), None),
    match_paren: Style::new(Some(Rgb(0xfe, 0x80, 0x19)), None).bold(),
    indent_scope: Style::new(Some(Rgb(0x50, 0x49, 0x45)), None),
    yank_highlight: Style::new(Some(Rgb(0x28, 0x28, 0x28)), Some(Rgb(0xfa, 0xbd, 0x2f))),
    float_bg: Style::new(Some(Rgb(0xeb, 0xdb, 0xb2)), Some(Rgb(0x1d, 0x20, 0x21))),
    float_border: Style::new(Some(Rgb(0x83, 0xa5, 0x98)), Some(Rgb(0x1d, 0x20, 0x21))),
};

pub const ALL_THEMES: &[&Theme] = &[&UNOKAI, &HABAMAX, &BLUE, &CATPPUCCIN, &GRUVBOX];

pub fn find_theme(name: &str) -> Option<&'static Theme> {
    ALL_THEMES.iter().copied().find(|t| t.name.eq_ignore_ascii_case(name))
}
