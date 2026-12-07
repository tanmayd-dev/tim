//! Full TUI renderer: splits, signcolumn, syntax, indentscope, statusline,
//! completion pmenu, which-key, undotree, explorer, and fzf-lua picker.

use std::collections::HashMap;

use crate::config;
use crate::editor::{Editor, Mode};
use crate::explorer::ExplorerState;
use crate::git::DiffSign;
use crate::lsp::{path_to_uri, Diagnostic};
use crate::syntax::highlight_line;
use crate::theme::Theme;
use crate::window::{LayoutNode, Rect, SplitDir};

pub fn render(ed: &mut Editor) {
    let w = ed.screen.width;
    let h = ed.screen.height;
    if w < 4 || h < 3 {
        return;
    }

    let theme = ed.theme;
    ed.screen.clear(theme.normal);

    let cmd_h = ed.options.cmdheight as u16;
    let work_h = h.saturating_sub(cmd_h);
    let root_area = Rect { x: 0, y: 0, w, h: work_h };

    // Collect window rectangles
    let mut rects = Vec::new();
    ed.current_tab().layout.collect_rects(root_area, &mut rects);
    let active_win_id = ed.active_window_id();

    // Draw split separators
    let layout_clone = ed.tabs[ed.active_tab].layout.clone();
    draw_separators(&mut ed.screen, &layout_clone, root_area, theme);

    // Undotree side panel if open
    let mut undotree_w = 0u16;
    if ed.show_undotree && w > 40 {
        undotree_w = 28.min(w / 3);
    }

    let mut active_cursor_screen: Option<(u16, u16)> = None;

    for &(win_id, mut rect) in &rects {
        if undotree_w > 0 && rect.x + rect.w == w {
            rect.w = rect.w.saturating_sub(undotree_w + 1);
        }
        let is_active = win_id == active_win_id;
        let win_pos = render_window(ed, win_id, rect, is_active, theme);
        if is_active {
            active_cursor_screen = win_pos;
        }
    }

    if undotree_w > 0 {
        render_undotree(ed, w - undotree_w, 0, undotree_w, work_h, theme);
    }

    // Overlays
    if ed.mode == Mode::Explorer {
        if let Some(ex) = &ed.explorer {
            render_explorer(&mut ed.screen, ex, root_area, theme);
        }
    } else if ed.mode == Mode::Picker {
        if let Some(pk) = &ed.picker {
            render_picker(&mut ed.screen, pk, w, work_h, theme);
        }
    } else {
        // Completion popup menu
        if ed.mode == Mode::Insert && !ed.comp_items.is_empty() {
            if let Some((cx, cy)) = active_cursor_screen {
                render_pmenu(ed, cx, cy, work_h, theme);
            }
        }
        // Which-key popup
        if ed.show_which_key && !ed.pending_keys.is_empty() {
            render_which_key(ed, w, work_h, theme);
        }
        // Popup info box (:buffers, :ConformInfo, :checkhealth, K hover, :!cmd)
        if let Some((title, lines)) = &ed.popup_info {
            render_popup_info(&mut ed.screen, title, lines, w, work_h, theme);
        }
    }

    // Command line / status message / wildmenu
    render_cmdline(ed, w, h, theme);

    // Hardware cursor
    match ed.mode {
        Mode::Command => {
            ed.screen.cursor_visible = true;
            ed.screen.cursor_bar = true;
            ed.screen.cursor_x = (1 + ed.cmdline.chars().count() as u16).min(w - 1);
            ed.screen.cursor_y = h - 1;
        }
        Mode::Search(_) => {
            ed.screen.cursor_visible = true;
            ed.screen.cursor_bar = true;
            ed.screen.cursor_x = (1 + ed.search_input.chars().count() as u16).min(w - 1);
            ed.screen.cursor_y = h - 1;
        }
        Mode::RenamePrompt => {
            ed.screen.cursor_visible = true;
            ed.screen.cursor_bar = true;
            let prefix_len = format!("Rename '{}' to: ", ed.rename_old).chars().count();
            let input_len = ed.rename_input.chars().count();
            ed.screen.cursor_x = ((prefix_len + input_len) as u16).min(w - 1);
            ed.screen.cursor_y = h - 1;
        }
        Mode::UndoTree => {
            ed.screen.cursor_visible = false;
        }
        Mode::Picker => {
            ed.screen.cursor_visible = false;
        }
        Mode::Explorer => {
            ed.screen.cursor_visible = false;
        }
        Mode::Insert | Mode::Terminal => {
            ed.screen.cursor_bar = true;
            if let Some((cx, cy)) = active_cursor_screen {
                ed.screen.cursor_visible = true;
                ed.screen.cursor_x = cx;
                ed.screen.cursor_y = cy;
            }
        }
        _ => {
            ed.screen.cursor_bar = false;
            if let Some((cx, cy)) = active_cursor_screen {
                ed.screen.cursor_visible = true;
                ed.screen.cursor_x = cx;
                ed.screen.cursor_y = cy;
            }
        }
    }
}

fn draw_separators(screen: &mut crate::term::Screen, node: &LayoutNode, area: Rect, theme: &Theme) {
    if let LayoutNode::Split { dir, ratio, first, second } = node {
        match dir {
            SplitDir::Vertical => {
                let w1 = ((area.w as f32 * *ratio).round() as u16)
                    .max(4)
                    .min(area.w.saturating_sub(5));
                if area.w > w1 + 1 {
                    let sep_x = area.x + w1;
                    for y in area.y..area.y + area.h {
                        screen.set(sep_x, y, '│', theme.sign_column);
                    }
                    first.collect_rects(area, &mut Vec::new());
                    let r1 = Rect { x: area.x, y: area.y, w: w1, h: area.h };
                    let r2 = Rect { x: sep_x + 1, y: area.y, w: area.w - w1 - 1, h: area.h };
                    draw_separators(screen, first, r1, theme);
                    draw_separators(screen, second, r2, theme);
                }
            }
            SplitDir::Horizontal => {
                let h1 = ((area.h as f32 * *ratio).round() as u16)
                    .max(2)
                    .min(area.h.saturating_sub(2));
                let r1 = Rect { x: area.x, y: area.y, w: area.w, h: h1 };
                let r2 = Rect { x: area.x, y: area.y + h1, w: area.w, h: area.h - h1 };
                draw_separators(screen, first, r1, theme);
                draw_separators(screen, second, r2, theme);
            }
        }
    }
}

fn render_window(
    ed: &mut Editor,
    win_id: usize,
    rect: Rect,
    is_active: bool,
    theme: &Theme,
) -> Option<(u16, u16)> {
    if rect.h < 2 || rect.w < 4 {
        return None;
    }
    let text_h = rect.h.saturating_sub(1) as usize;
    let buf_id = ed.windows.iter().find(|w| w.id == win_id)?.buffer_id;

    // Terminal buffer rendering
    if let Some(pty) = ed.terminals.get(&buf_id) {
        let mut all_lines = pty.lines.clone();
        if !pty.current_line.is_empty() {
            all_lines.push(pty.current_line.clone());
        }
        let start = all_lines.len().saturating_sub(text_h);
        for row_idx in 0..text_h {
            let y = rect.y + row_idx as u16;
            if let Some(line) = all_lines.get(start + row_idx) {
                ed.screen.put_str(rect.x, y, line, theme.normal, rect.w);
            }
        }
        // Statusline
        let st_y = rect.y + rect.h - 1;
        let st_style = if is_active { theme.statusline } else { theme.statusline_nc };
        ed.screen.fill_rect(rect.x, st_y, rect.w, 1, ' ', st_style);
        ed.screen.put_str(rect.x, st_y, " [Terminal] ", st_style, rect.w);
        let cur_y = rect.y + all_lines.len().saturating_sub(start).saturating_sub(1) as u16;
        let cur_x = rect.x + all_lines.last().map(|l| l.chars().count() as u16).unwrap_or(0).min(rect.w - 1);
        return Some((cur_x, cur_y));
    }

    let buf_idx = ed.buffers.iter().position(|b| b.id == buf_id)?;
    let line_count = ed.buffers[buf_idx].lines.len();

    let sign_w: u16 = if ed.options.signcolumn { 2 } else { 0 };
    let num_w: u16 = if ed.options.number || ed.options.relativenumber {
        (line_count.to_string().len() + 1).max(3) as u16
    } else {
        0
    };
    let gutter_w = sign_w + num_w;
    let text_w = rect.w.saturating_sub(gutter_w) as usize;

    // Update scroll
    let scrolloff = ed.options.scrolloff;
    let wrap = ed.options.wrap;
    let win = ed.windows.iter_mut().find(|w| w.id == win_id)?;
    win.update_scroll(text_h, text_w.max(1), scrolloff, line_count, wrap);
    let cursor = win.cursor;
    let scroll_row = win.scroll_row;
    let scroll_col = win.scroll_col;

    // Diagnostics & diff signs for this buffer
    let all_diags: Vec<Diagnostic> = if ed.options.diagnostics_enabled {
        if let Some(p) = &ed.buffers[buf_idx].path {
            let uri = path_to_uri(p);
            ed.lsp.diagnostics.get(&uri).cloned().unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut diags: HashMap<usize, &Diagnostic> = HashMap::new();
    for d in &all_diags {
        diags
            .entry(d.line)
            .and_modify(|cur: &mut &Diagnostic| {
                if d.severity < cur.severity {
                    *cur = d;
                }
            })
            .or_insert(d);
    }

    let diff_signs = ed.diff_cache.get(&buf_id);
    let ft = ed.buffers[buf_idx].filetype.clone();

    // Compute indentscope column for current cursor line
    let cur_indent = ed.buffers[buf_idx]
        .lines
        .get(cursor.row)
        .map(|l| l.chars().take_while(|c| *c == ' ').count())
        .unwrap_or(0);
    let indent_col = if cur_indent >= ed.options.tabstop {
        Some(cur_indent - ed.options.tabstop)
    } else {
        None
    };

    // Matching paren
    let match_pos = if is_active && ed.options.showmatch {
        find_matching_paren(&ed.buffers[buf_idx].lines, cursor.row, cursor.col)
    } else {
        None
    };

    // Visual selection bounds
    let vis_bounds = if is_active && matches!(ed.mode, Mode::Visual | Mode::VisualLine | Mode::VisualBlock) {
        ed.visual_anchor.map(|a| (a, cursor, ed.mode))
    } else {
        None
    };

    for row_off in 0..text_h {
        let line_idx = scroll_row + row_off;
        let y = rect.y + row_off as u16;
        if line_idx >= line_count {
            ed.screen.set(rect.x, y, '~', theme.line_nr);
            continue;
        }

        // 1. Sign column (diagnostics priority over git diff)
        if ed.options.signcolumn {
            if let Some(d) = diags.get(&line_idx) {
                let (ch, st) = match d.severity {
                    1 => ('E', theme.diag_error),
                    2 => ('W', theme.diag_warn),
                    3 => ('I', theme.diag_info),
                    _ => ('H', theme.diag_hint),
                };
                ed.screen.set(rect.x, y, ch, st);
            } else if let Some(ds) = diff_signs.and_then(|m| m.get(&line_idx)) {
                let (ch, st) = match ds {
                    DiffSign::Added => ('┃', theme.added),
                    DiffSign::Changed => ('┃', theme.changed),
                    DiffSign::Removed => ('_', theme.removed),
                };
                ed.screen.set(rect.x, y, ch, st);
            }
        }

        // 2. Line numbers
        if num_w > 0 {
            let num = if ed.options.relativenumber && line_idx != cursor.row {
                line_idx.abs_diff(cursor.row)
            } else {
                line_idx + 1
            };
            let st = if line_idx == cursor.row {
                theme.cursor_line_nr
            } else {
                theme.line_nr
            };
            let s = format!("{:>width$} ", num, width = (num_w - 1) as usize);
            ed.screen.put_str(rect.x + sign_w, y, &s, st, num_w);
        }

        // 3. Syntax-highlighted text
        let line_str = &ed.buffers[buf_idx].lines[line_idx];
        let chars: Vec<char> = line_str.chars().collect();
        let tokens = highlight_line(&ft, line_str);

        for col_off in 0..text_w {
            let char_idx = scroll_col + col_off;
            let x = rect.x + gutter_w + col_off as u16;

            let mut ch = chars.get(char_idx).copied().unwrap_or(' ');
            let mut st = tokens
                .get(char_idx)
                .map(|t| t.style(theme))
                .unwrap_or(theme.normal);

            // Indentscope guide on leading whitespace
            if ch == ' ' && Some(char_idx) == indent_col && chars.iter().take(char_idx + 1).all(|c| *c == ' ') {
                ch = ed.options.indentscope_symbol;
                st = theme.indent_scope;
            }

            // Matching paren
            if match_pos == Some((line_idx, char_idx)) {
                st = theme.match_paren;
            }

            // Search highlight
            if ed.search_active && ed.options.hlsearch && !ed.search_query.is_empty() {
                if is_in_search_match(line_str, char_idx, &ed.search_query, ed.options.ignorecase) {
                    st = theme.search;
                }
            }

            // Yank highlight
            if let Some(((yr1, yc1), (yr2, yc2))) = ed.yank_highlight {
                if (line_idx > yr1 || (line_idx == yr1 && char_idx >= yc1))
                    && (line_idx < yr2 || (line_idx == yr2 && char_idx <= yc2))
                {
                    st = theme.yank_highlight;
                }
            }

            // Diagnostic range highlight
            for d in &all_diags {
                if d.line == line_idx && char_idx >= d.col && char_idx < d.end_col {
                    let dst = match d.severity {
                        1 => theme.diag_error,
                        2 => theme.diag_warn,
                        3 => theme.diag_info,
                        _ => theme.diag_hint,
                    };
                    st.fg = dst.fg;
                    break;
                }
            }

            // Active snippet placeholder highlight
            if is_active {
                if let Some(snip) = &ed.active_snippet {
                    if let Some((sr, sc, ec)) = snip.current_range() {
                        if line_idx == sr && char_idx >= sc && char_idx < ec {
                            st = theme.visual;
                        }
                    }
                }
            }

            // Visual selection
            if let Some((a, b, vmode)) = vis_bounds {
                if is_selected(line_idx, char_idx, a, b, vmode) {
                    st = theme.visual;
                }
            }

            if char_idx < chars.len() || ch != ' ' || vis_bounds.is_some() {
                ed.screen.set(x, y, ch, st);
            }
        }

        // 4. Virtual text diagnostic on current line
        if is_active && line_idx == cursor.row {
            if let Some(d) = diags.get(&line_idx) {
                let end_col = chars.len().saturating_sub(scroll_col) + 2;
                if end_col < text_w {
                    let vx = rect.x + gutter_w + end_col as u16;
                    let avail = (text_w - end_col) as u16;
                    let msg = format!("■ {}", d.message);
                    let st = match d.severity {
                        1 => theme.diag_error,
                        2 => theme.diag_warn,
                        3 => theme.diag_info,
                        _ => theme.diag_hint,
                    };
                    ed.screen.put_str(vx, y, &msg, st, avail);
                }
            }
        }
    }

    // Statusline (`mini.statusline` layout)
    let st_y = rect.y + rect.h - 1;
    let st_style = if is_active { theme.statusline } else { theme.statusline_nc };
    ed.screen.fill_rect(rect.x, st_y, rect.w, 1, ' ', st_style);

    let mode_tag = if is_active {
        match ed.mode {
            Mode::Normal => " NORMAL ",
            Mode::Insert => " INSERT ",
            Mode::Visual => " VISUAL ",
            Mode::VisualLine => " V-LINE ",
            Mode::VisualBlock => " V-BLOCK ",
            Mode::Command => " COMMAND ",
            Mode::Search(_) => " SEARCH ",
            Mode::Explorer => " EXPLORER ",
            Mode::Picker => " PICKER ",
            Mode::Terminal => " TERM ",
            Mode::UndoTree => " UNDOTREE ",
            Mode::RenamePrompt => " RENAME ",
        }
    } else {
        " "
    };

    let branch = ed
        .git_branch
        .as_ref()
        .map(|b| format!("  {}", b))
        .unwrap_or_default();
    let lsp_names = ed.lsp.active_names_for(&ft);
    let lsp_str = if lsp_names.is_empty() {
        String::new()
    } else {
        format!(" [{}]", lsp_names.join(","))
    };
    let mod_str = if ed.buffers[buf_idx].modified { "[+]" } else { "" };
    let fname = ed.buffers[buf_idx].display_name();
    let left = format!("{}{}{}{} {}", mode_tag, branch, lsp_str, mod_str, fname);
    let right = format!("{}:{} ", cursor.row + 1, cursor.col + 1);

    ed.screen.put_str(rect.x, st_y, &left, st_style, rect.w);
    if rect.w as usize > right.len() + 2 {
        let rx = rect.x + rect.w - right.len() as u16;
        ed.screen.put_str(rx, st_y, &right, st_style, right.len() as u16);
    }

    let cx = rect.x + gutter_w + cursor.col.saturating_sub(scroll_col) as u16;
    let cy = rect.y + cursor.row.saturating_sub(scroll_row) as u16;
    Some((cx.min(rect.x + rect.w - 1), cy.min(rect.y + rect.h - 2)))
}

fn render_pmenu(ed: &mut Editor, cx: u16, cy: u16, max_h: u16, theme: &Theme) {
    let total = ed.comp_items.len();
    let count = total.min(ed.options.pumheight);
    if count == 0 {
        return;
    }
    let start_idx = if total <= count {
        0
    } else {
        ed.comp_selected
            .saturating_sub(count / 2)
            .min(total - count)
    };
    let visible = &ed.comp_items[start_idx..start_idx + count];
    let max_label = visible
        .iter()
        .map(|i| i.label.chars().count() + if i.is_snippet { 4 } else { 0 })
        .max()
        .unwrap_or(10)
        .clamp(12, 34);
    let max_detail = visible
        .iter()
        .filter_map(|i| i.detail.as_ref().map(|d| d.chars().count()))
        .max()
        .unwrap_or(0)
        .min(24);
    let menu_w = (max_label + if max_detail > 0 { max_detail + 2 } else { 0 } + 2)
        .min(ed.screen.width as usize) as u16;

    let start_y = if cy + 1 + count as u16 <= max_h {
        cy + 1
    } else {
        cy.saturating_sub(count as u16)
    };
    let start_x = cx.min(ed.screen.width.saturating_sub(menu_w));

    for (row_i, item) in visible.iter().enumerate() {
        let abs_i = start_idx + row_i;
        let st = if abs_i == ed.comp_selected {
            theme.pmenu_sel
        } else {
            theme.pmenu
        };
        ed.screen.fill_rect(start_x, start_y + row_i as u16, menu_w, 1, ' ', st);
        let label = if item.is_snippet {
            format!("{} [S]", item.label)
        } else {
            item.label.clone()
        };
        let text = if let Some(det) = &item.detail {
            format!("{:<w$}  {}", label, det, w = max_label)
        } else {
            label
        };
        ed.screen.put_str(
            start_x + 1,
            start_y + row_i as u16,
            &text,
            st,
            menu_w.saturating_sub(2),
        );
    }
}

fn render_which_key(ed: &mut Editor, w: u16, work_h: u16, theme: &Theme) {
    let prefix = &ed.pending_keys;
    let matches: Vec<(&str, &str)> = if prefix == " " {
        config::WHICH_KEY_GROUPS
            .iter()
            .map(|(k, d)| (k.strip_prefix("<leader>").unwrap_or(k), *d))
            .collect()
    } else {
        let needle = format!("<leader>{}", prefix.trim_start_matches(' '));
        config::WHICH_KEY_ITEMS
            .iter()
            .filter(|(k, _)| k.starts_with(&needle))
            .map(|(k, d)| (k.strip_prefix("<leader>").unwrap_or(k), *d))
            .collect()
    };
    if matches.is_empty() {
        return;
    }
    let rows = ((matches.len() + 2) / 3).min(8) as u16;
    let y0 = work_h.saturating_sub(rows + 2);
    ed.screen.fill_rect(0, y0, w, rows + 2, ' ', theme.float_bg);
    ed.screen.put_str(1, y0, " which-key ", theme.float_border, w.saturating_sub(2));
    let col_w = (w / 3).max(20);
    for (idx, (k, d)) in matches.iter().take((rows as usize) * 3).enumerate() {
        let r = idx / 3;
        let c = idx % 3;
        let x = 1 + (c as u16) * col_w;
        let y = y0 + 1 + r as u16;
        let label = format!("{} -> {}", k, d);
        ed.screen.put_str(x, y, &label, theme.float_bg, col_w.saturating_sub(2));
    }
}

fn render_undotree(ed: &mut Editor, x: u16, y: u16, w: u16, h: u16, theme: &Theme) {
    ed.screen.fill_rect(x, y, w, h, ' ', theme.float_bg);
    for row in y..y + h {
        ed.screen.set(x.saturating_sub(1), row, '│', theme.float_border);
    }
    let focused = ed.mode == Mode::UndoTree;
    let title = if focused {
        "Undotree [j/k:nav Enter:use q:close]"
    } else {
        "Undotree [<leader>u to focus]"
    };
    ed.screen.put_str(x + 1, y, title, theme.float_border, w.saturating_sub(2));

    let saved_id = ed.current_buffer().saved_node_id;
    let entries = ed.current_buffer().undo.tree_entries(saved_id);
    let list_h = h.saturating_sub(1) as usize;
    let start = ed.undotree_selected.saturating_sub(list_h / 2);

    for (row_i, ent) in entries.iter().skip(start).take(list_h).enumerate() {
        let abs_i = start + row_i;
        let cur_mark = if ent.is_current { "*" } else { " " };
        let save_mark = if ent.is_saved { "S" } else { " " };
        let label = format!(
            "{}{}{}{} #{} {} ({})",
            cur_mark, save_mark, ent.graph, "●", ent.seq, ent.delta, ent.age
        );
        let st = if focused && abs_i == ed.undotree_selected {
            theme.pmenu_sel
        } else if ent.is_current {
            theme.keyword
        } else {
            theme.float_bg
        };
        if focused && abs_i == ed.undotree_selected {
            ed.screen.fill_rect(x, y + 1 + row_i as u16, w, 1, ' ', st);
        }
        ed.screen.put_str(x + 1, y + 1 + row_i as u16, &label, st, w.saturating_sub(2));
    }
}

fn render_explorer(screen: &mut crate::term::Screen, ex: &ExplorerState, area: Rect, theme: &Theme) {
    screen.fill_rect(area.x, area.y, area.w, area.h, ' ', theme.normal);
    let hidden_tag = if ex.show_hidden { ".*" } else { "" };
    let filter_tag = if !ex.filter.is_empty() {
        format!(" [filter: {}]", ex.filter)
    } else {
        String::new()
    };
    let header = format!(
        " Ex{}: {}{}  [Enter:open o/v/t:split/tab -:up a:file d:dir c:cp r:mv D:del .:hidden /:flt]",
        hidden_tag,
        ex.dir.display(),
        filter_tag
    );
    screen.fill_rect(area.x, area.y, area.w, 1, ' ', theme.statusline);
    screen.put_str(area.x, area.y, &header, theme.statusline, area.w);

    let prompt_h: u16 = if ex.prompt.is_some() || ex.filtering { 1 } else { 0 };
    let list_h = area.h.saturating_sub(1 + prompt_h) as usize;
    let start = ex.selected.saturating_sub(list_h / 2);
    for i in 0..list_h {
        let idx = start + i;
        if let Some(ent) = ex.entries.get(idx) {
            let st = if idx == ex.selected { theme.pmenu_sel } else { theme.normal };
            if idx == ex.selected {
                screen.fill_rect(area.x, area.y + 1 + i as u16, area.w, 1, ' ', st);
            }
            let text = ExplorerState::format_entry(ent);
            screen.put_str(area.x + 1, area.y + 1 + i as u16, &text, st, area.w.saturating_sub(2));
        }
    }

    if let Some(p) = &ex.prompt {
        let py = area.y + area.h - 1;
        screen.fill_rect(area.x, py, area.w, 1, ' ', theme.pmenu);
        let msg = format!(" {} {}", p.label, p.input);
        screen.put_str(area.x, py, &msg, theme.pmenu, area.w);
    } else if ex.filtering {
        let py = area.y + area.h - 1;
        screen.fill_rect(area.x, py, area.w, 1, ' ', theme.pmenu);
        let msg = format!(" /{}", ex.filter);
        screen.put_str(area.x, py, &msg, theme.pmenu, area.w);
    }
}

fn render_picker(screen: &mut crate::term::Screen, pk: &crate::picker::PickerState, w: u16, h: u16, theme: &Theme) {
    let pw = (w * 9 / 10).max(30).min(w);
    let ph = (h * 8 / 10).max(12).min(h);
    let px = (w - pw) / 2;
    let py = (h - ph) / 2;

    screen.fill_rect(px, py, pw, ph, ' ', theme.float_bg);
    // Border
    for x in px..px + pw {
        screen.set(x, py, '─', theme.float_border);
        screen.set(x, py + ph - 1, '─', theme.float_border);
    }
    for y in py..py + ph {
        screen.set(px, y, '│', theme.float_border);
        screen.set(px + pw - 1, y, '│', theme.float_border);
    }
    screen.put_str(px + 2, py, &format!(" {} ({}/{}) ", pk.title, pk.filtered.len(), pk.all_items.len()), theme.float_border, pw - 4);

    // Query bar
    screen.put_str(px + 2, py + 1, &format!("> {}", pk.query), theme.string, pw - 4);

    let list_w = pw / 2;
    let prev_x = px + list_w + 1;
    let prev_w = pw.saturating_sub(list_w + 2);
    for y in py + 2..py + ph - 1 {
        screen.set(px + list_w, y, '│', theme.float_border);
    }

    let list_h = ph.saturating_sub(3) as usize;
    let start = pk.selected.saturating_sub(list_h / 2);
    for i in 0..list_h {
        let f_idx = start + i;
        if let Some(&item_idx) = pk.filtered.get(f_idx) {
            let st = if f_idx == pk.selected { theme.pmenu_sel } else { theme.float_bg };
            if f_idx == pk.selected {
                screen.fill_rect(px + 1, py + 2 + i as u16, list_w - 1, 1, ' ', st);
            }
            screen.put_str(px + 2, py + 2 + i as u16, &pk.all_items[item_idx].display, st, list_w - 3);
        }
        if let Some(pline) = pk.preview_lines.get(i) {
            screen.put_str(prev_x, py + 2 + i as u16, pline, theme.float_bg, prev_w);
        }
    }
}

fn render_popup_info(screen: &mut crate::term::Screen, title: &str, lines: &[String], w: u16, h: u16, theme: &Theme) {
    let pw = (w * 3 / 4).max(30).min(w);
    let ph = (lines.len() as u16 + 2).min(h.saturating_sub(2)).max(4);
    let px = (w - pw) / 2;
    let py = (h - ph) / 2;
    screen.fill_rect(px, py, pw, ph, ' ', theme.float_bg);
    screen.put_str(px + 1, py, &format!(" {} (Esc/q to close) ", title), theme.float_border, pw - 2);
    for (i, l) in lines.iter().take((ph - 2) as usize).enumerate() {
        screen.put_str(px + 2, py + 1 + i as u16, l, theme.float_bg, pw - 4);
    }
}

fn render_cmdline(ed: &mut Editor, w: u16, h: u16, theme: &Theme) {
    let y = h - 1;
    ed.screen.fill_rect(0, y, w, 1, ' ', theme.normal);
    match ed.mode {
        Mode::Command => {
            if ed.options.wildmenu && !ed.wild_matches.is_empty() && h > 2 {
                ed.screen.fill_rect(0, y - 1, w, 1, ' ', theme.pmenu);
                let mut wx = 1u16;
                for (i, m) in ed.wild_matches.iter().enumerate() {
                    let st = if i == ed.wild_idx { theme.pmenu_sel } else { theme.pmenu };
                    let s = format!(" {} ", m);
                    ed.screen.put_str(wx, y - 1, &s, st, w.saturating_sub(wx));
                    wx += s.len() as u16;
                    if wx >= w {
                        break;
                    }
                }
            }
            let s = format!(":{}", ed.cmdline);
            ed.screen.put_str(0, y, &s, theme.normal, w);
        }
        Mode::Search(forward) => {
            let prefix = if forward { '/' } else { '?' };
            let s = format!("{}{}", prefix, ed.search_input);
            ed.screen.put_str(0, y, &s, theme.normal, w);
        }
        Mode::RenamePrompt => {
            let s = format!("Rename '{}' to: {}", ed.rename_old, ed.rename_input);
            ed.screen.put_str(0, y, &s, theme.pmenu, w);
        }
        _ => {
            if !ed.status_msg.is_empty() {
                ed.screen.put_str(0, y, &ed.status_msg, theme.normal, w);
            } else if ed.options.showmode {
                let m = match ed.mode {
                    Mode::Insert => "-- INSERT --",
                    Mode::Visual => "-- VISUAL --",
                    Mode::VisualLine => "-- VISUAL LINE --",
                    Mode::VisualBlock => "-- VISUAL BLOCK --",
                    Mode::Terminal => "-- TERMINAL --",
                    _ => "",
                };
                if !m.is_empty() {
                    ed.screen.put_str(0, y, m, theme.keyword, w);
                }
            }
            if !ed.recording_reg.is_none() {
                let rec = format!("recording @{}", ed.recording_reg.unwrap());
                ed.screen.put_str(w.saturating_sub(rec.len() as u16 + 2), y, &rec, theme.statement, 20);
            }
        }
    }
}

fn is_selected(
    row: usize,
    col: usize,
    a: crate::buffer::Cursor,
    b: crate::buffer::Cursor,
    mode: Mode,
) -> bool {
    let (start, end) = if (a.row, a.col) <= (b.row, b.col) { (a, b) } else { (b, a) };
    match mode {
        Mode::VisualLine => row >= start.row && row <= end.row,
        Mode::VisualBlock => {
            let c1 = a.col.min(b.col);
            let c2 = a.col.max(b.col);
            row >= start.row && row <= end.row && col >= c1 && col <= c2
        }
        Mode::Visual => {
            if row < start.row || row > end.row {
                false
            } else if start.row == end.row {
                col >= start.col && col <= end.col
            } else if row == start.row {
                col >= start.col
            } else if row == end.row {
                col <= end.col
            } else {
                true
            }
        }
        _ => false,
    }
}

fn is_in_search_match(line: &str, char_idx: usize, query: &str, ic: bool) -> bool {
    let q = query.trim_start_matches("\\<").trim_end_matches("\\>");
    if q.is_empty() {
        return false;
    }
    let hay = if ic { line.to_lowercase() } else { line.to_string() };
    let needle = if ic { q.to_lowercase() } else { q.to_string() };
    let mut start = 0;
    while let Some(pos) = hay[start..].find(&needle) {
        let abs_b = start + pos;
        let c_start = line[..abs_b].chars().count();
        let c_end = c_start + needle.chars().count();
        if char_idx >= c_start && char_idx < c_end {
            return true;
        }
        start = abs_b + needle.len().max(1);
    }
    false
}

fn find_matching_paren(lines: &[String], row: usize, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = lines.get(row)?.chars().collect();
    let ch = *chars.get(col)?;
    let (open, close, dir): (char, char, isize) = match ch {
        '(' => ('(', ')', 1),
        '[' => ('[', ']', 1),
        '{' => ('{', '}', 1),
        ')' => ('(', ')', -1),
        ']' => ('[', ']', -1),
        '}' => ('{', '}', -1),
        _ => return None,
    };
    let mut depth = 0isize;
    let mut r = row as isize;
    let mut c = col as isize;
    let mut steps = 0;
    while r >= 0 && (r as usize) < lines.len() && steps < 5000 {
        let lchars: Vec<char> = lines[r as usize].chars().collect();
        while c >= 0 && (c as usize) < lchars.len() {
            let cur = lchars[c as usize];
            if cur == open {
                depth += 1;
            } else if cur == close {
                depth -= 1;
            }
            if depth == 0 && (r as usize, c as usize) != (row, col) {
                return Some((r as usize, c as usize));
            }
            c += dir;
            steps += 1;
        }
        r += dir;
        if r >= 0 && (r as usize) < lines.len() {
            c = if dir > 0 { 0 } else { lines[r as usize].chars().count() as isize - 1 };
        }
    }
    None
}
