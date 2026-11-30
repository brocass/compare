use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Vec2};
use std::fs;
use std::path::{Path, PathBuf};

pub const BYTES_PER_ROW: usize = 16;

pub struct HexSession {
    pub lpath: PathBuf,
    pub rpath: PathBuf,
    left: Vec<u8>,
    right: Vec<u8>,
    total_rows: usize,
    diff_rows: Vec<usize>,
    pub only_diff: bool,
    pos: usize,
    pending: Option<f32>,
}

impl HexSession {
    pub fn open(l: &Path, r: &Path) -> Result<Self, String> {
        let left = fs::read(l).map_err(|e| format!("Cannot read {}: {e}", l.display()))?;
        let right = fs::read(r).map_err(|e| format!("Cannot read {}: {e}", r.display()))?;
        let longest = left.len().max(right.len());
        let total_rows = longest.div_ceil(BYTES_PER_ROW);
        let mut diff_rows = Vec::new();
        for row in 0..total_rows {
            let start = row * BYTES_PER_ROW;
            let end = (start + BYTES_PER_ROW).min(longest);
            if (start..end).any(|i| left.get(i) != right.get(i)) {
                diff_rows.push(row);
            }
        }
        Ok(HexSession {
            lpath: l.to_path_buf(),
            rpath: r.to_path_buf(),
            left,
            right,
            total_rows,
            diff_rows,
            only_diff: false,
            pos: 0,
            pending: None,
        })
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let row_h = 18.0;
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut self.only_diff, "Show differences only").changed() {
                self.pos = 0;
            }
            let n = self.diff_rows.len();
            if ui.add_enabled(n > 0, egui::Button::new("< Previous difference")).clicked() {
                self.pos = (self.pos + n - 1) % n;
                self.pending = Some(self.pos_offset(row_h));
            }
            if ui.add_enabled(n > 0, egui::Button::new("Next difference >")).clicked() {
                self.pos = (self.pos + 1) % n;
                self.pending = Some(self.pos_offset(row_h));
            }
            let msg = if n == 0 {
                "The bytes are identical".to_string()
            } else {
                format!("{} differing row(s) of {}", n, self.total_rows)
            };
            ui.label(msg);
            ui.separator();
            ui.label(format!(
                "Left: {} bytes   Right: {} bytes",
                self.left.len(),
                self.right.len()
            ));
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(self.lpath.display().to_string()).strong());
            ui.label("  |  ");
            ui.label(egui::RichText::new(self.rpath.display().to_string()).strong());
        });
        ui.separator();

        let font = FontId::monospace(13.0);
        let cw = ui.fonts(|f| f.glyph_width(&font, '0'));
        let count = if self.only_diff { self.diff_rows.len() } else { self.total_rows };

        let off = self.pending.take();
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(o) = off {
            sa = sa.vertical_scroll_offset(o);
        }
        let text_color = ui.visuals().text_color();
        let diff_bg = Color32::from_rgb(120, 40, 40);
        let gray = Color32::from_gray(150);
        let left = &self.left;
        let right = &self.right;
        let diff_rows = &self.diff_rows;
        let only = self.only_diff;
        sa.show_rows(ui, row_h, count, |ui, range| {
            for idx in range {
                let row = if only { diff_rows[idx] } else { idx };
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
                let painter = ui.painter_at(rect);
                let x0 = rect.left() + 4.0;
                let cy = rect.center().y;
                painter.text(
                    Pos2::new(x0, cy),
                    Align2::LEFT_CENTER,
                    format!("{:08X}", row * BYTES_PER_ROW),
                    font.clone(),
                    gray,
                );
                let hex_l = x0 + 10.0 * cw;
                let ascii_l = hex_l + 3.0 * cw * BYTES_PER_ROW as f32 + 2.0 * cw;
                let hex_r = ascii_l + cw * BYTES_PER_ROW as f32 + 4.0 * cw;
                let ascii_r = hex_r + 3.0 * cw * BYTES_PER_ROW as f32 + 2.0 * cw;
                for j in 0..BYTES_PER_ROW {
                    let i = row * BYTES_PER_ROW + j;
                    let lb = left.get(i).copied();
                    let rb = right.get(i).copied();
                    let differs = lb != rb;
                    let parts = [(lb, hex_l, ascii_l), (rb, hex_r, ascii_r)];
                    for (b, hx, ax) in parts {
                        let hx = hx + 3.0 * cw * j as f32;
                        let ax = ax + cw * j as f32;
                        if differs {
                            let hr = Rect::from_min_size(Pos2::new(hx, rect.top()), Vec2::new(2.0 * cw, row_h));
                            let ar = Rect::from_min_size(Pos2::new(ax, rect.top()), Vec2::new(cw, row_h));
                            painter.rect_filled(hr, 0.0, diff_bg);
                            painter.rect_filled(ar, 0.0, diff_bg);
                        }
                        match b {
                            Some(v) => {
                                painter.text(Pos2::new(hx, cy), Align2::LEFT_CENTER, format!("{v:02X}"), font.clone(), text_color);
                                let c = if (0x20..0x7f).contains(&v) { v as char } else { '.' };
                                painter.text(Pos2::new(ax, cy), Align2::LEFT_CENTER, c.to_string(), font.clone(), text_color);
                            }
                            None => {}
                        }
                    }
                }
            }
        });
    }

    fn pos_offset(&self, row_h: f32) -> f32 {
        if self.only_diff {
            self.pos as f32 * row_h
        } else {
            self.diff_rows.get(self.pos).copied().unwrap_or(0) as f32 * row_h
        }
    }
}
