use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Vec2};
use std::fs;
use std::path::{Path, PathBuf};

pub const CONTEXT_LINES: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Same,
    Unimportant,
    Important,
}

#[derive(Clone, Copy)]
pub struct DRow {
    pub l: Option<usize>,
    pub r: Option<usize>,
    pub kind: Kind,
}

#[derive(Clone, Copy)]
pub struct Section {
    pub row_start: usize,
    pub ls: usize,
    pub le: usize,
    pub rs: usize,
    pub re: usize,
}

pub fn split_text(s: &str) -> (Vec<String>, String, bool) {
    let eol = if s.contains("\r\n") { "\r\n" } else { "\n" }.to_string();
    let nl = s.ends_with('\n');
    let mut lines: Vec<String> = s
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if nl || s.is_empty() {
        lines.pop();
    }
    (lines, eol, nl)
}

fn join_text(lines: &[String], eol: &str, nl: bool) -> String {
    let mut s = lines.join(eol);
    if nl && !lines.is_empty() {
        s.push_str(eol);
    }
    s
}

fn norm(s: &str, ignore_case: bool, ignore_ws: bool) -> String {
    let mut t = if ignore_ws {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        s.to_string()
    };
    if ignore_case {
        t = t.to_lowercase();
    }
    t
}

pub fn diff_lines(left: &[String], right: &[String], ic: bool, iw: bool) -> (Vec<DRow>, Vec<Section>) {
    let lk: Vec<String> = left.iter().map(|s| norm(s, ic, iw)).collect();
    let rk: Vec<String> = right.iter().map(|s| norm(s, ic, iw)).collect();
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &lk, &rk);
    let mut rows = Vec::new();
    for op in ops {
        match op {
            similar::DiffOp::Equal { old_index, new_index, len } => {
                for i in 0..len {
                    let (a, b) = (old_index + i, new_index + i);
                    let kind = if left[a] == right[b] { Kind::Same } else { Kind::Unimportant };
                    rows.push(DRow { l: Some(a), r: Some(b), kind });
                }
            }
            similar::DiffOp::Delete { old_index, old_len, .. } => {
                for i in 0..old_len {
                    rows.push(DRow { l: Some(old_index + i), r: None, kind: Kind::Important });
                }
            }
            similar::DiffOp::Insert { new_index, new_len, .. } => {
                for i in 0..new_len {
                    rows.push(DRow { l: None, r: Some(new_index + i), kind: Kind::Important });
                }
            }
            similar::DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                for i in 0..old_len.max(new_len) {
                    rows.push(DRow {
                        l: (i < old_len).then(|| old_index + i),
                        r: (i < new_len).then(|| new_index + i),
                        kind: Kind::Important,
                    });
                }
            }
        }
    }

    let mut sections = Vec::new();
    let (mut nl, mut nr) = (0usize, 0usize);
    let mut cur: Option<Section> = None;
    for (idx, row) in rows.iter().enumerate() {
        let after_l = row.l.map(|l| l + 1).unwrap_or(nl);
        let after_r = row.r.map(|r| r + 1).unwrap_or(nr);
        if row.kind != Kind::Same {
            match cur.as_mut() {
                Some(s) => {
                    s.le = after_l;
                    s.re = after_r;
                }
                None => {
                    cur = Some(Section { row_start: idx, ls: nl, le: after_l, rs: nr, re: after_r });
                }
            }
        } else if let Some(s) = cur.take() {
            sections.push(s);
        }
        nl = after_l;
        nr = after_r;
    }
    if let Some(s) = cur.take() {
        sections.push(s);
    }
    (rows, sections)
}

pub struct TextSession {
    pub lpath: PathBuf,
    pub rpath: PathBuf,
    left: Vec<String>,
    right: Vec<String>,
    leol: String,
    reol: String,
    lnl: bool,
    rnl: bool,
    rows: Vec<DRow>,
    sections: Vec<Section>,
    pub ignore_case: bool,
    pub ignore_ws: bool,
    pub diff_only: bool,
    pub visible_ws: bool,
    pub edit_mode: bool,
    lbuf: String,
    rbuf: String,
    cur: usize,
    pending: Option<f32>,
    view: Vec<usize>,
    dirty_l: bool,
    dirty_r: bool,
    pub message: String,
}

impl TextSession {
    pub fn open(l: &Path, r: &Path) -> Result<Self, String> {
        let lb = fs::read(l).map_err(|e| format!("Cannot read {}: {e}", l.display()))?;
        let rb = fs::read(r).map_err(|e| format!("Cannot read {}: {e}", r.display()))?;
        let (left, leol, lnl) = split_text(&String::from_utf8_lossy(&lb));
        let (right, reol, rnl) = split_text(&String::from_utf8_lossy(&rb));
        let mut s = TextSession {
            lpath: l.to_path_buf(),
            rpath: r.to_path_buf(),
            left,
            right,
            leol,
            reol,
            lnl,
            rnl,
            rows: Vec::new(),
            sections: Vec::new(),
            ignore_case: false,
            ignore_ws: false,
            diff_only: false,
            visible_ws: false,
            edit_mode: false,
            lbuf: String::new(),
            rbuf: String::new(),
            cur: 0,
            pending: None,
            view: Vec::new(),
            dirty_l: false,
            dirty_r: false,
            message: String::new(),
        };
        s.recompute();
        Ok(s)
    }

    fn recompute(&mut self) {
        let (rows, sections) = diff_lines(&self.left, &self.right, self.ignore_case, self.ignore_ws);
        self.rows = rows;
        self.sections = sections;
        if self.cur >= self.sections.len() {
            self.cur = 0;
        }
        self.rebuild_view();
        if self.edit_mode {
            self.fill_bufs();
        }
    }

    fn rebuild_view(&mut self) {
        if !self.diff_only {
            self.view = (0..self.rows.len()).collect();
            return;
        }
        let n = self.rows.len();
        let mut keep = vec![false; n];
        for (i, r) in self.rows.iter().enumerate() {
            if r.kind != Kind::Same {
                let lo = i.saturating_sub(CONTEXT_LINES);
                let hi = (i + CONTEXT_LINES).min(n.saturating_sub(1));
                for k in keep.iter_mut().take(hi + 1).skip(lo) {
                    *k = true;
                }
            }
        }
        self.view = (0..n).filter(|&i| keep[i]).collect();
    }

    fn fill_bufs(&mut self) {
        self.lbuf = join_text(&self.left, "\n", self.lnl);
        self.rbuf = join_text(&self.right, "\n", self.rnl);
    }

    fn view_pos(&self, row: usize) -> usize {
        self.view.iter().position(|&r| r >= row).unwrap_or(0)
    }

    fn goto_section(&mut self, idx: usize, row_h: f32) {
        if let Some(s) = self.sections.get(idx) {
            self.cur = idx;
            self.pending = Some(self.view_pos(s.row_start) as f32 * row_h);
        }
    }

    fn save(&mut self, left: bool) {
        if left {
            let (lines, eol, nl) = (&self.left, &self.leol, self.lnl);
            let text = join_text(lines, eol, nl);
            match fs::write(&self.lpath, text) {
                Ok(()) => {
                    self.dirty_l = false;
                    self.message = format!("Saved {}", self.lpath.display());
                }
                Err(e) => self.message = format!("Could not save: {e}"),
            }
        } else {
            let (lines, eol, nl) = (&self.right, &self.reol, self.rnl);
            let text = join_text(lines, eol, nl);
            match fs::write(&self.rpath, text) {
                Ok(()) => {
                    self.dirty_r = false;
                    self.message = format!("Saved {}", self.rpath.display());
                }
                Err(e) => self.message = format!("Could not save: {e}"),
            }
        }
    }

    fn copy_section(&mut self, to_right: bool) {
        let Some(s) = self.sections.get(self.cur).copied() else {
            return;
        };
        if to_right {
            let block: Vec<String> = self.left[s.ls..s.le].to_vec();
            self.right.splice(s.rs..s.re, block);
            self.dirty_r = true;
            self.message = "Copied the difference to the right side. Save to keep it.".into();
        } else {
            let block: Vec<String> = self.right[s.rs..s.re].to_vec();
            self.left.splice(s.ls..s.le, block);
            self.dirty_l = true;
            self.message = "Copied the difference to the left side. Save to keep it.".into();
        }
        self.recompute();
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let mut changed_opts = false;
        ui.horizontal_wrapped(|ui| {
            changed_opts |= ui.checkbox(&mut self.ignore_case, "Ignore case").changed();
            changed_opts |= ui.checkbox(&mut self.ignore_ws, "Ignore whitespace").changed();
            if ui.checkbox(&mut self.diff_only, "Show differences only").changed() {
                self.rebuild_view();
            }
            ui.checkbox(&mut self.visible_ws, "Visible whitespace");
            if ui.checkbox(&mut self.edit_mode, "Edit text").changed() {
                if self.edit_mode {
                    self.fill_bufs();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let row_h = 18.0;
            let n = self.sections.len();
            if ui.add_enabled(n > 0, egui::Button::new("< Previous difference")).clicked() {
                let idx = (self.cur + n - 1) % n;
                self.goto_section(idx, row_h);
            }
            if ui.add_enabled(n > 0, egui::Button::new("Next difference >")).clicked() {
                let idx = (self.cur + 1) % n;
                self.goto_section(idx, row_h);
            }
            let label = if n == 0 {
                "No differences".to_string()
            } else {
                format!("Difference {} of {}", self.cur + 1, n)
            };
            ui.label(label);
            ui.separator();
            if ui.add_enabled(n > 0, egui::Button::new("Copy this difference to right >")).clicked() {
                self.copy_section(true);
            }
            if ui.add_enabled(n > 0, egui::Button::new("< Copy this difference to left")).clicked() {
                self.copy_section(false);
            }
            ui.separator();
            if ui.add_enabled(self.dirty_l, egui::Button::new("Save left")).clicked() {
                self.save(true);
            }
            if ui.add_enabled(self.dirty_r, egui::Button::new("Save right")).clicked() {
                self.save(false);
            }
        });
        if changed_opts {
            self.recompute();
        }
        if !self.message.is_empty() {
            ui.label(egui::RichText::new(&self.message).italics());
        }
        ui.separator();

        if self.edit_mode {
            let mut changed = [false, false];
            ui.columns(2, |cols| {
                cols[0].label(self.lpath.display().to_string());
                let rl = egui::TextEdit::multiline(&mut self.lbuf)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(30);
                changed[0] = cols[0].add(rl).changed();
                cols[1].label(self.rpath.display().to_string());
                let rr = egui::TextEdit::multiline(&mut self.rbuf)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(30);
                changed[1] = cols[1].add(rr).changed();
            });
            if changed[0] {
                let (lines, _, nl) = split_text(&self.lbuf);
                self.left = lines;
                self.lnl = nl;
                self.dirty_l = true;
            }
            if changed[1] {
                let (lines, _, nl) = split_text(&self.rbuf);
                self.right = lines;
                self.rnl = nl;
                self.dirty_r = true;
            }
            if changed[0] || changed[1] {
                self.recompute();
            }
            return;
        }

        let font = FontId::monospace(13.0);
        let row_h = 18.0;
        let num_w = 56.0;
        ui.horizontal(|ui| {
            ui.add_space(num_w);
            ui.label(egui::RichText::new(self.lpath.display().to_string()).strong());
            ui.add_space(ui.available_width() / 2.0 - 40.0);
            ui.label(egui::RichText::new(self.rpath.display().to_string()).strong());
        });

        let off = self.pending.take();
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(o) = off {
            sa = sa.vertical_scroll_offset(o);
        }
        let total = self.view.len();
        let text_color = ui.visuals().text_color();
        let gray = crate::theme::gray();
        let vws = self.visible_ws;
        let left = &self.left;
        let right = &self.right;
        let rows = &self.rows;
        let view = &self.view;
        sa.show_rows(ui, row_h, total, |ui, range| {
            for idx in range {
                let row = rows[view[idx]];
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
                let painter = ui.painter_at(rect);
                let pane = (rect.width() - 2.0 * num_w) / 2.0;
                let bg = match row.kind {
                    Kind::Important => Some(crate::theme::current().diff_bg()),
                    Kind::Unimportant => Some(crate::theme::current().unimportant_bg()),
                    Kind::Same => None,
                };
                if let Some(c) = bg {
                    painter.rect_filled(rect, 0.0, c);
                }
                let cy = rect.center().y;
                let lx = rect.left();
                let rx = rect.left() + num_w + pane;
                let show = |s: &str| -> String {
                    if vws {
                        s.replace(' ', "\u{00b7}").replace('\t', "\u{00bb}   ")
                    } else {
                        s.replace('\t', "    ")
                    }
                };
                if let Some(l) = row.l {
                    painter.text(Pos2::new(lx + num_w - 8.0, cy), Align2::RIGHT_CENTER, (l + 1).to_string(), font.clone(), gray);
                    let clip = Rect::from_min_max(Pos2::new(lx + num_w + 4.0, rect.top()), Pos2::new(rx - 4.0, rect.bottom()));
                    painter.with_clip_rect(clip).text(Pos2::new(lx + num_w + 4.0, cy), Align2::LEFT_CENTER, show(&left[l]), font.clone(), text_color);
                }
                if let Some(r) = row.r {
                    painter.text(Pos2::new(rx + num_w - 8.0, cy), Align2::RIGHT_CENTER, (r + 1).to_string(), font.clone(), gray);
                    let clip = Rect::from_min_max(Pos2::new(rx + num_w + 4.0, rect.top()), Pos2::new(rect.right() - 4.0, rect.bottom()));
                    painter.with_clip_rect(clip).text(Pos2::new(rx + num_w + 4.0, cy), Align2::LEFT_CENTER, show(&right[r]), font.clone(), text_color);
                }
            }
        });
    }
}
