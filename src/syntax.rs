//! Fast built-in syntax highlighter for all languages in the Neovim config.

use crate::theme::{Style, Theme};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Normal,
    Comment,
    String,
    Number,
    Keyword,
    Type,
    Function,
    Special,
    Added,
    Removed,
    Changed,
}

impl TokenKind {
    pub fn style(self, theme: &Theme) -> Style {
        match self {
            TokenKind::Normal => theme.normal,
            TokenKind::Comment => theme.comment,
            TokenKind::String => theme.string,
            TokenKind::Number => theme.constant,
            TokenKind::Keyword => theme.keyword,
            TokenKind::Type => theme.typ,
            TokenKind::Function => theme.function,
            TokenKind::Special => theme.special,
            TokenKind::Added => theme.added,
            TokenKind::Removed => theme.removed,
            TokenKind::Changed => theme.changed,
        }
    }
}

/// Highlight a single line into per-char TokenKinds.
pub fn highlight_line(ft: &str, line: &str) -> Vec<TokenKind> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut out = vec![TokenKind::Normal; n];
    if n == 0 || ft.is_empty() {
        return out;
    }

    if ft == "diff" {
        let kind = if line.starts_with('+') && !line.starts_with("+++") {
            TokenKind::Added
        } else if line.starts_with('-') && !line.starts_with("---") {
            TokenKind::Removed
        } else if line.starts_with("@@") {
            TokenKind::Special
        } else if line.starts_with("diff ") || line.starts_with("index ") {
            TokenKind::Comment
        } else {
            TokenKind::Normal
        };
        out.fill(kind);
        return out;
    }

    if ft == "markdown" {
        if line.starts_with('#') {
            out.fill(TokenKind::Keyword);
            return out;
        }
        if line.starts_with('>') {
            out.fill(TokenKind::Comment);
            return out;
        }
        // Highlight [[wikilinks]] and `code`
        let mut i = 0;
        while i < n {
            if chars[i] == '`' {
                let start = i;
                i += 1;
                while i < n && chars[i] != '`' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
                out[start..i].fill(TokenKind::String);
            } else if i + 1 < n && chars[i] == '[' && chars[i + 1] == '[' {
                let start = i;
                i += 2;
                while i + 1 < n && !(chars[i] == ']' && chars[i + 1] == ']') {
                    i += 1;
                }
                if i + 1 < n {
                    i += 2;
                }
                out[start..i].fill(TokenKind::Special);
            } else {
                i += 1;
            }
        }
        return out;
    }

    let (line_comment, has_block_comment, keywords, types) = lang_spec(ft);
    let mut i = 0;
    while i < n {
        // Line comment
        if let Some(lc) = line_comment {
            if matches_str_at(&chars, i, lc) {
                out[i..n].fill(TokenKind::Comment);
                break;
            }
        }
        // Block comment /* ... */
        if has_block_comment && i + 1 < n && chars[i] == '/' && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            if i + 1 < n {
                i += 2;
            } else {
                i = n;
            }
            out[start..i].fill(TokenKind::Comment);
            continue;
        }

        // Preprocessor / macro / attribute
        if (ft == "c" || ft == "cpp") && chars[i] == '#' && chars[..i].iter().all(|c| c.is_whitespace()) {
            out[i..n].fill(TokenKind::Special);
            break;
        }

        // Strings
        if chars[i] == '"' || chars[i] == '\'' || (chars[i] == '`' && (ft == "go" || ft == "javascript" || ft == "typescript" || ft == "bash")) {
            let quote = chars[i];
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && quote != '`' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out[start..i].fill(TokenKind::String);
            continue;
        }

        // Numbers
        if chars[i].is_ascii_digit()
            && (i == 0 || (!chars[i - 1].is_alphanumeric() && chars[i - 1] != '_'))
        {
            let start = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            out[start..i].fill(TokenKind::Number);
            continue;
        }

        // Identifiers / Keywords / Types / Functions
        if chars[i].is_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let kind = if keywords.contains(&word.as_str()) {
                TokenKind::Keyword
            } else if types.contains(&word.as_str()) {
                TokenKind::Type
            } else if word == "true" || word == "false" || word == "nil" || word == "None" || word == "null" || word == "NULL" || word == "True" || word == "False" {
                TokenKind::Number
            } else if i < n && chars[i] == '(' {
                TokenKind::Function
            } else {
                TokenKind::Normal
            };
            out[start..i].fill(kind);
            continue;
        }

        i += 1;
    }

    out
}

fn matches_str_at(chars: &[char], idx: usize, pat: &str) -> bool {
    let plen = pat.chars().count();
    if idx + plen > chars.len() {
        return false;
    }
    pat.chars().enumerate().all(|(k, c)| chars[idx + k] == c)
}

fn lang_spec(ft: &str) -> (Option<&'static str>, bool, &'static [&'static str], &'static [&'static str]) {
    match ft {
        "lua" => (
            Some("--"),
            false,
            &["local", "function", "end", "if", "then", "else", "elseif", "for", "in", "do", "while", "repeat", "until", "return", "break", "and", "or", "not"],
            &["vim", "string", "table", "math", "os", "io", "require", "ipairs", "pairs", "pcall"],
        ),
        "python" => (
            Some("#"),
            false,
            &["def", "class", "if", "elif", "else", "for", "while", "in", "return", "import", "from", "as", "with", "try", "except", "finally", "raise", "pass", "break", "continue", "and", "or", "not", "is", "lambda", "yield", "async", "await"],
            &["int", "str", "float", "bool", "list", "dict", "set", "tuple", "self", "cls", "Any", "Optional", "List", "Dict"],
        ),
        "c" | "cpp" => (
            Some("//"),
            true,
            &["if", "else", "for", "while", "do", "switch", "case", "default", "break", "continue", "return", "goto", "struct", "union", "enum", "typedef", "sizeof", "static", "extern", "const", "volatile", "inline", "class", "public", "private", "protected", "virtual", "namespace", "using", "template", "typename", "new", "delete"],
            &["void", "int", "char", "short", "long", "float", "double", "signed", "unsigned", "bool", "size_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int32_t", "int64_t", "std", "string", "vector"],
        ),
        "go" | "gomod" => (
            Some("//"),
            true,
            &["package", "import", "func", "return", "if", "else", "for", "range", "switch", "case", "default", "select", "go", "defer", "chan", "struct", "interface", "type", "var", "const", "map", "break", "continue", "fallthrough"],
            &["int", "int64", "int32", "uint", "uint64", "string", "bool", "byte", "rune", "float64", "error", "any", "context"],
        ),
        "rust" => (
            Some("//"),
            true,
            &["fn", "let", "mut", "const", "static", "pub", "use", "mod", "crate", "super", "self", "Self", "struct", "enum", "trait", "impl", "for", "in", "while", "loop", "if", "else", "match", "return", "break", "continue", "where", "as", "async", "await", "move", "unsafe"],
            &["i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize", "f32", "f64", "bool", "char", "str", "String", "Vec", "Option", "Result", "Box", "Some", "None", "Ok", "Err"],
        ),
        "java" => (
            Some("//"),
            true,
            &["public", "private", "protected", "class", "interface", "extends", "implements", "static", "final", "abstract", "if", "else", "for", "while", "do", "switch", "case", "default", "break", "continue", "return", "new", "try", "catch", "finally", "throw", "throws", "import", "package"],
            &["void", "int", "long", "double", "float", "boolean", "char", "byte", "String", "List", "Map", "Set", "Object"],
        ),
        "bash" => (
            Some("#"),
            false,
            &["if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "case", "esac", "function", "return", "local", "export", "set", "unset"],
            &["echo", "cd", "pwd", "exit", "source"],
        ),
        "toml" | "yaml" => (
            Some("#"),
            false,
            &[],
            &[],
        ),
        "json" => (None, false, &[], &[]),
        "vim" => (
            Some("\""),
            false,
            &["set", "let", "if", "else", "endif", "function", "endfunction", "return", "map", "nmap", "vmap", "imap", "autocmd", "call"],
            &[],
        ),
        _ => (Some("//"), true, &[], &[]),
    }
}
