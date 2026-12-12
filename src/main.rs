mod folder;
mod hex;
mod media;
mod text;

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use folder::{FolderSession, Node, OpKind, Status, View};
use hex::HexSession;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use text::TextSession;

// Folder/text colors per provided icon set.
pub(crate) const RED: Color32 = Color32::from_rgb(229, 67, 80); // #E54350 newer/different
pub(crate) const PURPLE: Color32 = Color32::from_rgb(151, 97, 228); // #9761E4 orphan
pub(crate) const GRAY: Color32 = Color32::from_rgb(142, 142, 142); // #8E8E8E unknown/older
const UNKNOWN: Color32 = GRAY;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Sessions,
    Folders,
    Text,
    Hex,
    Media,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedSession {
    name: String,
    left: String,
    right: String,
    masks: String,
}

fn sessions_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let path = PathBuf::from(home).join(".local/share/compare-app/sessions.json");
        if path.parent().map(|p| fs::create_dir_all(p).is_ok()).unwrap_or(false) {
            return path;
        }
    }
    std::env::temp_dir().join("compare-app-sessions.json")
}

fn load_saved_sessions() -> Vec<SavedSession> {
    let path = sessions_path();
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn short_path(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return "(empty)".to_string();
    }
    let trimmed = t.trim_end_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() >= 2 {
        format!("{}/{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else {
        t.to_string()
    }
}

fn session_title(s: &FolderSession) -> String {
    format!("{} <> {}", short_path(&s.left), short_path(&s.right))
}

struct App {
    tab: Tab,
    folder_sessions: Vec<FolderSession>,
    active_folder: usize,
    saved: Vec<SavedSession>,
    pending_save: bool,
    text: Option<TextSession>,
    hex: Option<HexSession>,
    text_form: (String, String),
    hex_form: (String, String),
    shot: Option<String>,
    frames: u32,
    shot_requested: bool,
    show_legend: bool,
    folder_icons: Option<FolderIcons>,
    bc_icons: Option<BcIcons>,
    /// Open Session Settings dialog, if any.
    settings_ui: Option<SessionSettingsUi>,
    media: Option<media::MediaSession>,
}

#[derive(Clone)]
struct FolderIcons {
    loading: egui::TextureHandle,
    closed_white: egui::TextureHandle,
    open_white: egui::TextureHandle,
    closed_red: egui::TextureHandle,
    open_red: egui::TextureHandle,
    closed_purple: egui::TextureHandle,
    open_purple: egui::TextureHandle,
}

fn is_text(p: &Path) -> bool {
    match fs::read(p) {
        Ok(b) => !b.contains(&0) && std::str::from_utf8(&b).is_ok(),
        Err(_) => false,
    }
}

fn side_colors(status: Status, scanned: bool) -> (Option<Color32>, Option<Color32>) {
    if !scanned {
        return (Some(GRAY), Some(GRAY));
    }
    match status {
        Status::Same => (Some(Color32::WHITE), Some(Color32::WHITE)), // white, not theme grey
        Status::LeftNewer => (Some(RED), Some(GRAY)),
        Status::RightNewer => (Some(GRAY), Some(RED)),
        Status::Different => (Some(RED), Some(RED)),
        Status::LeftOrphan => (Some(PURPLE), None),
        Status::RightOrphan => (None, Some(PURPLE)),
    }
}

fn tint_color(tint: Option<Status>, _left: bool) -> Option<Color32> {
    match tint? {
        Status::Same => None,
        Status::LeftNewer | Status::RightNewer | Status::Different => Some(RED),
        Status::LeftOrphan | Status::RightOrphan => Some(PURPLE),
    }
}

fn status_glyph(n: &Node, _ui: &egui::Ui) -> (&'static str, Color32) {
    if !n.scanned {
        return ("?", UNKNOWN);
    }    match n.status {
        Status::Same => ("=", Color32::WHITE),
        Status::LeftNewer => ("<", RED),
        Status::RightNewer => (">", RED),
        Status::Different => ("!=", RED),
        Status::LeftOrphan => ("<", PURPLE),
        Status::RightOrphan => (">", PURPLE),
    }
}

fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> egui::TextureHandle {
    let img = image::load_from_memory(bytes)
        .unwrap_or_else(|_| image::DynamicImage::ImageRgba8(image::RgbaImage::new(1, 1)))
        .into_rgba8();
    let (w, h) = img.dimensions();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

impl FolderIcons {
    fn load(ctx: &egui::Context) -> Self {
        FolderIcons {
            loading: load_png(ctx, "folder-loading", include_bytes!("../assets/icons/loading-folder-250-grey.png")),
            closed_white: load_png(ctx, "folder-closed-white", include_bytes!("../assets/icons/closed-folder-250-white.png")),
            open_white: load_png(ctx, "folder-open-white", include_bytes!("../assets/icons/open-folder-250-white.png")),
            closed_red: load_png(ctx, "folder-closed-red", include_bytes!("../assets/icons/closed-folder-250-red.png")),
            open_red: load_png(ctx, "folder-open-red", include_bytes!("../assets/icons/open-folder-250-red.png")),
            closed_purple: load_png(ctx, "folder-closed-purple", include_bytes!("../assets/icons/closed-folder-250-purple.png")),
            open_purple: load_png(ctx, "folder-open-purple", include_bytes!("../assets/icons/open-folder-250-purple.png")),
        }
    }

    fn texture(&self, scanned: bool, expanded: bool, tint: Option<Status>) -> &egui::TextureHandle {
        if !scanned {
            return &self.loading;
        }
        match tint {
            Some(Status::LeftOrphan | Status::RightOrphan) => if expanded { &self.open_purple } else { &self.closed_purple },
            Some(Status::LeftNewer | Status::RightNewer | Status::Different) => if expanded { &self.open_red } else { &self.closed_red },
            _ => if expanded { &self.open_white } else { &self.closed_white },
        }
    }
}

fn folder_icon(ui: &mut egui::Ui, icons: Option<&FolderIcons>, scanned: bool, expanded: bool, tint: Option<Status>) -> egui::Response {
    let size = Vec2::new(18.0, 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if let Some(icons) = icons {
        let tex = icons.texture(scanned, expanded, tint);
        ui.painter().image(tex.id(), rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    }
    response
}

fn file_icon(ui: &mut egui::Ui, color: Option<Color32>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
    let c = color.unwrap_or_else(|| ui.visuals().weak_text_color());
    let body = Rect::from_min_max(rect.min + Vec2::new(0.0, 1.0), rect.min + Vec2::new(12.0, 15.0));
    ui.painter().rect_stroke(body, 1.0, Stroke::new(1.0_f32, c), egui::StrokeKind::Middle);
    ui.painter().line_segment(
        [body.min + Vec2::new(7.0, 0.0), body.min + Vec2::new(11.0, 4.0)],
        Stroke::new(1.0_f32, c),
    );
    ui.painter().line_segment(
        [body.min + Vec2::new(7.0, 4.0), body.min + Vec2::new(11.0, 4.0)],
        Stroke::new(1.0_f32, c),
    );
    response
}

/// Beyond Compare toolbar icons, cropped from the original application.
struct BcIcons {
    home: egui::TextureHandle,
    sessions: egui::TextureHandle,
    all: egui::TextureHandle,
    diffs: egui::TextureHandle,
    same: egui::TextureHandle,
    structure: egui::TextureHandle,
    copy: egui::TextureHandle,
    expand: egui::TextureHandle,
    collapse: egui::TextureHandle,
    select: egui::TextureHandle,
    files: egui::TextureHandle,
    refresh: egui::TextureHandle,
    swap: egui::TextureHandle,
    stop: egui::TextureHandle,
    filters: egui::TextureHandle,
    peek: egui::TextureHandle,
    up: egui::TextureHandle,
    browse: egui::TextureHandle,
}

impl BcIcons {
    fn load(ctx: &egui::Context) -> Self {
        let png = |name: &str, bytes: &[u8]| load_png(ctx, &format!("bc-{name}"), bytes);
        BcIcons {
            home: png("home", include_bytes!("../assets/icons/bc/home.png")),
            sessions: png("sessions", include_bytes!("../assets/icons/bc/sessions.png")),
            all: png("all", include_bytes!("../assets/icons/bc/all.png")),
            diffs: png("diffs", include_bytes!("../assets/icons/bc/diffs.png")),
            same: png("same", include_bytes!("../assets/icons/bc/same.png")),
            structure: png("structure", include_bytes!("../assets/icons/bc/structure.png")),
            copy: png("copy", include_bytes!("../assets/icons/bc/copy.png")),
            expand: png("expand", include_bytes!("../assets/icons/bc/expand.png")),
            collapse: png("collapse", include_bytes!("../assets/icons/bc/collapse.png")),
            select: png("select", include_bytes!("../assets/icons/bc/select.png")),
            files: png("files", include_bytes!("../assets/icons/bc/files.png")),
            refresh: png("refresh", include_bytes!("../assets/icons/bc/refresh.png")),
            swap: png("swap", include_bytes!("../assets/icons/bc/swap.png")),
            stop: png("stop", include_bytes!("../assets/icons/bc/stop.png")),
            filters: png("filters", include_bytes!("../assets/icons/bc/filters.png")),
            peek: png("peek", include_bytes!("../assets/icons/bc/peek.png")),
            up: png("up", include_bytes!("../assets/icons/bc/up.png")),
            browse: png("browse", include_bytes!("../assets/icons/bc/browse.png")),
        }
    }
}

/// Actions the toolbar/menus can request, applied after all borrowing widgets are done.
#[derive(Clone, Copy, PartialEq)]
enum TAction {
    Home,
    SessionsTab,
    NewSession,
    #[allow(dead_code)]
    OpenSaved(usize),
    Refresh,
    Swap,
    Stop,
    Expand,
    Collapse,
    View(View),
    CopyRight,
    CopyLeft,
    DelLeft,
    DelRight,
    Sync,
    SelectAllFiles,
    SelectAll,
    ClearSelection,
    SaveSession,
    SessionSettings,
    ClearSession,
    CloseTab,
    UpOneLevel,
    TextTab,
    HexTab,
    Legend,
}

#[derive(PartialEq, Clone, Copy)]
enum SettingsTab {
    Specs,
    Comparison,
    Handling,
    NameFilters,
}

/// Working copy behind the Session Settings dialog, applied on OK.
struct SessionSettingsUi {
    tab: SettingsTab,
    left: String,
    right: String,
    disable_left: bool,
    disable_right: bool,
    description: String,
    last_modified: String,
    size: bool,
    time: bool,
    tolerance: u64,
    contents: bool,
    override_quick: bool,
    filename_case: bool,
    align_ext: bool,
    background_scan: bool,
    scan_orphan_top: bool,
    expand_on_load: bool,
    expand_only_diff: bool,
    inc_files: String,
    exc_files: String,
    inc_dirs: String,
    exc_dirs: String,
}

impl SessionSettingsUi {
    fn snapshot(s: &FolderSession) -> Self {
        let (inc, exc, inc_dirs, exc_dirs) = split_masks(&s.masks_text);
        SessionSettingsUi {
            tab: SettingsTab::Specs,
            left: s.left.clone(),
            right: s.right.clone(),
            disable_left: s.locked,
            disable_right: s.locked,
            description: s.description.clone(),
            last_modified: fmt_time(std::time::SystemTime::now()),
            size: s.opts.size,
            time: s.opts.time,
            tolerance: s.opts.tolerance_secs,
            contents: s.opts.contents,
            override_quick: s.opts.override_quick,
            filename_case: s.opts.filename_case,
            align_ext: s.opts.align_ext,
            background_scan: s.opts.background_scan,
            scan_orphan_top: s.opts.scan_orphan_top,
            expand_on_load: s.opts.expand_on_load,
            expand_only_diff: s.opts.expand_only_diff,
            inc_files: inc,
            exc_files: exc,
            inc_dirs,
            exc_dirs,
        }
    }
}

/// Split a combined filter string into (include files, exclude files,
/// include folders, exclude folders), one entry per line.
fn split_masks(text: &str) -> (String, String, String, String) {
    let mut inc = Vec::new();
    let mut exc = Vec::new();
    let mut incd = Vec::new();
    let mut excd = Vec::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (neg, body) = match part.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, part),
        };
        if body.ends_with('\\') || body.ends_with('/') {
            let dir = body.trim_end_matches(['\\', '/']);
            if neg {
                excd.push(dir.to_string());
            } else {
                incd.push(dir.to_string());
            }
        } else if neg {
            exc.push(body.to_string());
        } else {
            inc.push(body.to_string());
        }
    }
    (
        inc.join("\n"),
        exc.join("\n"),
        incd.join("\n"),
        excd.join("\n"),
    )
}

/// Rebuild the combined filter string from the Name Filters boxes.
fn join_masks(inc_files: &str, exc_files: &str, exc_dirs: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for line in inc_files.lines().map(str::trim).filter(|l| !l.is_empty()) {
        parts.push(line.to_string());
    }
    for line in exc_files.lines().map(str::trim).filter(|l| !l.is_empty()) {
        parts.push(format!("-{line}"));
    }
    for line in exc_dirs.lines().map(str::trim).filter(|l| !l.is_empty()) {
        parts.push(format!("-{line}\\"));
    }
    parts.join(";")
}

/// A Beyond Compare style toolbar button: icon on top, small caption below.
/// `menu` draws a small dropdown triangle (painted, since the caption font has
/// no ▾ glyph) instead of appending it to the caption.
fn tool_button(
    ui: &mut egui::Ui,
    tex: &egui::TextureHandle,
    label: &str,
    enabled: bool,
    selected: bool,
    menu: bool,
) -> egui::Response {
    let caption_font = egui::FontId::proportional(10.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), caption_font.clone(), Color32::WHITE);
    let mut width = galley.size().x.max(22.0) + 6.0;
    if menu {
        width += 6.0;
    }
    let size = Vec2::new(width, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    if selected || (resp.hovered() && enabled) {
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else {
            ui.visuals().widgets.hovered.bg_fill
        };
        ui.painter().rect_filled(rect, 3.0, fill);
    }

    let tint = if enabled {
        Color32::WHITE
    } else {
        Color32::from_rgb(120, 120, 120)
    };
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.center().x, rect.min.y + 11.0),
        Vec2::splat(20.0),
    );
    ui.painter()
        .image(tex.id(), icon_rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
    if !galley.is_empty() {
        ui.painter().text(
            egui::pos2(rect.center().x, rect.max.y - 1.0),
            egui::Align2::CENTER_BOTTOM,
            label,
            caption_font,
            if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() },
        );
    }
    if menu {
        // Small filled down-triangle to the right of the caption.
        let c = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
        let x = rect.right() - 4.0;
        let y = rect.max.y - 9.0;
        ui.painter().add(egui::Shape::convex_polygon(
            vec![egui::pos2(x - 3.0, y - 1.5), egui::pos2(x + 3.0, y - 1.5), egui::pos2(x, y + 2.5)],
            c,
            Stroke::NONE,
        ));
    }
    resp
}

/// A small square icon button (used beside the folder paths).
fn icon_button(ui: &mut egui::Ui, tex: &egui::TextureHandle) -> egui::Response {
    let size = Vec2::splat(20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill);
    }
    ui.painter().image(
        tex.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    resp
}

/// Toggle-and-show a popup menu under a toolbar button.
fn popup_menu<R>(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let popup_id = ui.id().with("popup").with(resp.id);
    if resp.clicked() {
        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
    }
    egui::popup_below_widget(
        ui,
        popup_id,
        resp,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            // Wide enough that menu captions like "Copy to right" never wrap.
            ui.set_min_width(170.0);
            add_contents(ui)
        },
    )
}

/// The Beyond Compare Session menu, shared by the menu bar and toolbar popup.
fn session_menu_items(
    ui: &mut egui::Ui,
    s: &mut FolderSession,
    action: &mut Option<TAction>,
    deferred: &mut Option<TAction>,
) {
    if ui.button("New Session").clicked() {
        *deferred = Some(TAction::NewSession);
        ui.close_menu();
    }
    if ui.button("New Tab").clicked() {
        *deferred = Some(TAction::NewSession);
        ui.close_menu();
    }
    if ui.button("Open Session").clicked() {
        *deferred = Some(TAction::SessionsTab);
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Save Session").clicked() {
        *deferred = Some(TAction::SaveSession);
        ui.close_menu();
    }
    if ui.button("Save Session As…").clicked() {
        *deferred = Some(TAction::SaveSession);
        ui.close_menu();
    }
    if ui.button("Session Settings…").clicked() {
        *deferred = Some(TAction::SessionSettings);
        ui.close_menu();
    }
    if ui.checkbox(&mut s.locked, "Locked").clicked() {
        ui.close_menu();
    }
    if ui.button("Clear Session").clicked() {
        *action = Some(TAction::ClearSession);
        ui.close_menu();
    }
    if ui.button("Close Tab").clicked() {
        *deferred = Some(TAction::CloseTab);
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Swap Sides").clicked() {
        *action = Some(TAction::Swap);
        ui.close_menu();
    }
    ui.add_enabled(false, egui::Button::new("Back"));
    ui.add_enabled(false, egui::Button::new("Forward"));
    ui.add_enabled(false, egui::Button::new("Browse for Folder"));
    if ui.button("Up One Level").clicked() {
        *action = Some(TAction::UpOneLevel);
        ui.close_menu();
    }
}

/// Open the desktop's native folder picker (XDG portal), starting in
/// `current` when it still points at a directory. Returns None on cancel.
fn choose_folder(current: &str, title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    let trimmed = current.trim();
    let start = if trimmed.is_empty() {
        std::env::var_os("HOME").map(PathBuf::from)
    } else {
        let path = PathBuf::from(trimmed);
        if path.is_dir() {
            Some(path)
        } else {
            path.parent().map(Path::to_path_buf)
        }
    };
    if let Some(dir) = start.filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

impl App {
    fn new(shot: Option<String>) -> Self {
        let mut app = App {
            tab: Tab::Folders,
            folder_sessions: vec![FolderSession::new(String::new(), String::new())],
            active_folder: 0,
            saved: load_saved_sessions(),
            pending_save: false,
            text: None,
            hex: None,
            text_form: (String::new(), String::new()),
            hex_form: (String::new(), String::new()),
            shot,
            frames: 0,
            shot_requested: false,
            show_legend: false,
            folder_icons: None,
            bc_icons: None,
            settings_ui: None,
            media: None,
        };
        if app.shot.is_some() {
            app.load_sample();
        }
        app
    }

    fn new_folder_session(&mut self) {
        self.folder_sessions.push(FolderSession::new(String::new(), String::new()));
        self.active_folder = self.folder_sessions.len() - 1;
        self.tab = Tab::Folders;
    }

    fn save_active_session(&mut self) {
        let s = &self.folder_sessions[self.active_folder];
        if s.left.trim().is_empty() && s.right.trim().is_empty() {
            return;
        }
        let name = session_title(s);
        if let Some(existing) = self.saved.iter_mut().find(|x| x.left == s.left && x.right == s.right) {
            existing.name = name;
            existing.masks = s.masks_text.clone();
        } else {
            self.saved.push(SavedSession {
                name,
                left: s.left.clone(),
                right: s.right.clone(),
                masks: s.masks_text.clone(),
            });
        }
        if self.saved.len() > 50 {
            self.saved.truncate(50);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.saved) {
            let _ = fs::write(sessions_path(), json);
        }
    }

    fn open_saved(&mut self, index: usize) {
        let Some(saved) = self.saved.get(index).cloned() else {
            return;
        };
        let mut session = FolderSession::new(saved.left, saved.right);
        session.masks_text = saved.masks;
        session.start_compare();
        session.say(format!("Load comparison: {} <-> {}", session.left.trim(), session.right.trim()));
        self.folder_sessions.push(session);
        self.active_folder = self.folder_sessions.len() - 1;
        self.tab = Tab::Folders;
    }

    fn load_sample(&mut self) {
        // COMPARE_SAMPLE_LEFT/RIGHT allow pointing the screenshot/self-test
        // mode at real folders (e.g. to check font rendering).
        let (l, r) = match (
            std::env::var("COMPARE_SAMPLE_LEFT"),
            std::env::var("COMPARE_SAMPLE_RIGHT"),
        ) {
            (Ok(l), Ok(r)) => (l, r),
            _ => match folder::make_sample() {
                Ok((l, r)) => (l, r),
                Err(e) => {
                    self.folder_sessions[self.active_folder].say(format!("Could not create sample folders: {e}"));
                    return;
                }
            },
        };
        let s = &mut self.folder_sessions[self.active_folder];
        s.left = l;
        s.right = r;
        s.compare();
        s.say("Sample folders loaded. Click a file pair to compare it.");
    }

    fn open_pair(&mut self, rel: &str) {
        let s = &mut self.folder_sessions[self.active_folder];
        let Some(n) = s.order.iter().find(|n| n.rel == rel) else {
            return;
        };
        // Alignment keys may be case/stem folded; file access always uses the
        // real per-side rel path.
        let lp = n.left.as_ref().map(|x| s.lroot().join(&x.rel));
        let rp = n.right.as_ref().map(|x| s.rroot().join(&x.rel));
        let (Some(lp), Some(rp)) = (lp, rp) else {
            s.say("Both sides must be files to compare them.");
            return;
        };
        if !lp.is_file() || !rp.is_file() {
            s.say("Both sides must be files to compare them.");
            return;
        }
        if media::is_media(&lp) || media::is_media(&rp) {
            match media::MediaSession::open(&lp, &rp) {
                Ok(m) => {
                    self.media = Some(m);
                    self.tab = Tab::Media;
                }
                Err(e) => s.say(e),
            }
            return;
        }
        if is_text(&lp) && is_text(&rp) {
            match TextSession::open(&lp, &rp) {
                Ok(t) => {
                    self.text = Some(t);
                    self.tab = Tab::Text;
                }
                Err(e) => s.say(e),
            }
        } else {
            match HexSession::open(&lp, &rp) {
                Ok(h) => {
                    self.hex = Some(h);
                    self.tab = Tab::Hex;
                }
                Err(e) => s.say(e),
            }
        }
    }

    fn sessions_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sessions");
        ui.label("Saved comparisons. Opening one adds a new tab so you can keep several comparisons open.");
        if ui.button("New comparison").clicked() {
            self.new_folder_session();
        }
        ui.separator();
        let mut remove = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            if self.saved.is_empty() {
                ui.label("No saved sessions yet. Enter a folder path and press Enter in Folder Compare.");
            }
            for i in 0..self.saved.len() {
                let saved = self.saved[i].clone();
                ui.horizontal(|ui| {
                    if ui.button("Open").clicked() {
                        self.open_saved(i);
                    }
                    ui.label(&saved.name);
                    ui.label(RichText::new(format!("{} <> {}", saved.left, saved.right)).weak());
                    if ui.small_button("×").clicked() {
                        remove = Some(i);
                    }
                });
            }
        });
        if let Some(i) = remove {
            self.saved.remove(i);
            if let Ok(json) = serde_json::to_string_pretty(&self.saved) {
                let _ = fs::write(sessions_path(), json);
            }
        }
    }

    fn folder_view(&mut self, ui: &mut egui::Ui) {
        let mut open_rel: Option<String> = None;
        let mut click: Option<(String, bool, bool)> = None;
        let mut header_click: Option<usize> = None;
        let mut toggle: Option<String> = None;
        let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
        let shift = ui.input(|i| i.modifiers.shift);
        let bc = self.bc_icons.get_or_insert_with(|| BcIcons::load(ui.ctx()));
        let icons = self.folder_icons.get_or_insert_with(|| FolderIcons::load(ui.ctx()));
        let s = &mut self.folder_sessions[self.active_folder];
        s.poll_scan();
        s.poll_ops();
        let ops_busy = s.ops_running();
        if s.scanning {
            ui.ctx().request_repaint();
        }

        // ---- Menu bar ----------------------------------------------------
        let mut action: Option<TAction> = None;
        let mut deferred: Option<TAction> = None;
        egui::menu::bar(ui, |ui| {
            ui.menu_button("Session", |ui| {
                session_menu_items(ui, s, &mut action, &mut deferred);
            });
            ui.menu_button("Actions", |ui| {
                if ui.add_enabled(!ops_busy, egui::Button::new("Preview sync")).clicked() {
                    action = Some(TAction::Sync);
                    ui.close_menu();
                }
                if ui.add_enabled(!ops_busy, egui::Button::new("Copy to right")).clicked() {
                    action = Some(TAction::CopyRight);
                    ui.close_menu();
                }
                if ui.add_enabled(!ops_busy, egui::Button::new("Copy to left")).clicked() {
                    action = Some(TAction::CopyLeft);
                    ui.close_menu();
                }
                if ui.add_enabled(!ops_busy, egui::Button::new("Delete on left")).clicked() {
                    action = Some(TAction::DelLeft);
                    ui.close_menu();
                }
                if ui.add_enabled(!ops_busy, egui::Button::new("Delete on right")).clicked() {
                    action = Some(TAction::DelRight);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Clear selection").clicked() {
                    action = Some(TAction::ClearSelection);
                    ui.close_menu();
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.button("Clear selection").clicked() {
                    action = Some(TAction::ClearSelection);
                    ui.close_menu();
                }
            });
            ui.menu_button("View", |ui| {
                if ui.button("All").clicked() {
                    action = Some(TAction::View(View::All));
                    ui.close_menu();
                }
                if ui.button("Differences").clicked() {
                    action = Some(TAction::View(View::Differences));
                    ui.close_menu();
                }
                if ui.button("Same").clicked() {
                    action = Some(TAction::View(View::Same));
                    ui.close_menu();
                }
                ui.separator();
                if ui.checkbox(&mut s.flat, "Flat view").changed() {
                    ui.close_menu();
                }
                if ui.checkbox(&mut s.always_folders, "Always show folders").clicked() {
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Expand all").clicked() {
                    action = Some(TAction::Expand);
                    ui.close_menu();
                }
                if ui.button("Collapse all").clicked() {
                    action = Some(TAction::Collapse);
                    ui.close_menu();
                }
            });
            ui.menu_button("Search", |ui| {
                ui.add_enabled(false, egui::Button::new("Find…"));
            });
            ui.menu_button("Tools", |ui| {
                if ui.button("Text Compare").clicked() {
                    action = Some(TAction::TextTab);
                    ui.close_menu();
                }
                if ui.button("Hex Compare").clicked() {
                    action = Some(TAction::HexTab);
                    ui.close_menu();
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Legend").clicked() {
                    action = Some(TAction::Legend);
                    ui.close_menu();
                }
            });
        });

        // ---- Toolbar ------------------------------------------------------
        let mut apply_filters = false;
        let mut open_rel_peek: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            // Tight spacing so the whole toolbar fits one line at the default
            // window size.
            ui.spacing_mut().item_spacing.x = 2.0;
            if tool_button(ui, &bc.home, "Home", true, false, false).clicked() {
                deferred = Some(TAction::Home);
            }
            let sessions = tool_button(ui, &bc.sessions, "Sessions", true, false, true);
            popup_menu(ui, &sessions, |ui| {
                session_menu_items(ui, s, &mut action, &mut deferred);
            });

            ui.separator();
            if tool_button(ui, &bc.all, "All", true, s.view == View::All, false).clicked() {
                action = Some(TAction::View(View::All));
            }
            if tool_button(ui, &bc.diffs, "Diffs", true, s.view == View::Differences, false).clicked() {
                action = Some(TAction::View(View::Differences));
            }
            if tool_button(ui, &bc.same, "Same", true, s.view == View::Same, false).clicked() {
                action = Some(TAction::View(View::Same));
            }

            ui.separator();
            let structure = tool_button(ui, &bc.structure, "Structure", true, false, true);
            popup_menu(ui, &structure, |ui| {
                if ui.checkbox(&mut s.flat, "Flat view").changed() {
                    ui.close_menu();
                }
                if ui.checkbox(&mut s.always_folders, "Always show folders").clicked() {
                    ui.close_menu();
                }
            });

            ui.separator();
            let copy = tool_button(ui, &bc.copy, "Copy", !ops_busy, false, true);
            popup_menu(ui, &copy, |ui| {
                let any = !s.selected.is_empty();
                if ui.add_enabled(any && !ops_busy, egui::Button::new("Copy to right")).clicked() {
                    action = Some(TAction::CopyRight);
                    ui.close_menu();
                }
                if ui.add_enabled(any && !ops_busy, egui::Button::new("Copy to left")).clicked() {
                    action = Some(TAction::CopyLeft);
                    ui.close_menu();
                }
                if ui.add_enabled(any && !ops_busy, egui::Button::new("Delete on left")).clicked() {
                    action = Some(TAction::DelLeft);
                    ui.close_menu();
                }
                if ui.add_enabled(any && !ops_busy, egui::Button::new("Delete on right")).clicked() {
                    action = Some(TAction::DelRight);
                    ui.close_menu();
                }
                ui.separator();
                if ui.add_enabled(s.compared && !ops_busy, egui::Button::new("Preview sync")).clicked() {
                    action = Some(TAction::Sync);
                    ui.close_menu();
                }
            });

            if tool_button(ui, &bc.expand, "Expand", true, false, false).clicked() {
                action = Some(TAction::Expand);
            }
            if tool_button(ui, &bc.collapse, "Collapse", true, false, false).clicked() {
                action = Some(TAction::Collapse);
            }

            ui.separator();
            // Select marks every visible folder and file; Files selects files only.
            if tool_button(ui, &bc.select, "Select", true, false, false).clicked() {
                action = Some(TAction::SelectAll);
            }
            if tool_button(ui, &bc.files, "Files", true, false, false).clicked() {
                action = Some(TAction::SelectAllFiles);
            }

            ui.separator();
            if tool_button(ui, &bc.refresh, "Refresh", !ops_busy, false, false).clicked() {
                action = Some(TAction::Refresh);
            }
            if tool_button(ui, &bc.swap, "Swap", !ops_busy, false, false).clicked() {
                action = Some(TAction::Swap);
            }
            if tool_button(ui, &bc.stop, "Stop", s.scanning, false, false).clicked() {
                action = Some(TAction::Stop);
            }

            ui.separator();
            ui.label("Filters:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut s.masks_text)
                    .desired_width(120.0)
                    .hint_text("*.*"),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                apply_filters = true;
            }
            if tool_button(ui, &bc.filters, "Filters", true, false, false).clicked() {
                apply_filters = true;
            }
            ui.separator();
            if tool_button(ui, &bc.peek, "Peek", true, false, false).clicked() {
                let picked: Vec<&String> = s
                    .selected
                    .iter()
                    .filter(|rel| s.order.iter().any(|n| &n.rel == *rel && !n.is_dir))
                    .collect();
                if picked.len() == 1 {
                    open_rel_peek = Some(picked[0].to_string());
                } else {
                    s.say("Select a file first, then Peek to compare it.");
                }
            }
        });

        if apply_filters && s.compared {
            s.start_compare();
        }
        match action {
            Some(TAction::View(v)) => {
                s.view = v;
                s.refresh();
            }
            Some(TAction::Expand) => {
                s.collapsed.clear();
                let dirs = s.dir_rels();
                s.ensure_scanned(&dirs);
                s.refresh();
            }
            Some(TAction::Collapse) => {
                s.collapsed = s.dir_rels().into_iter().collect();
                s.refresh();
            }
            Some(TAction::CopyRight) if !s.locked => s.planned_selection(OpKind::Copy { to_left: false }),
            Some(TAction::CopyLeft) if !s.locked => s.planned_selection(OpKind::Copy { to_left: true }),
            Some(TAction::DelLeft) if !s.locked => s.planned_selection(OpKind::Delete { left: true }),
            Some(TAction::DelRight) if !s.locked => s.planned_selection(OpKind::Delete { left: false }),
            Some(TAction::Sync) if !s.locked => s.planned_sync(),
            Some(TAction::CopyRight | TAction::CopyLeft | TAction::DelLeft | TAction::DelRight | TAction::Sync) => {
                s.say("Session is locked.");
            }
            Some(TAction::SelectAllFiles) => {
                for n in &s.order {
                    if n.visible && !n.is_dir {
                        s.selected.insert(n.rel.clone());
                    }
                }
            }
            Some(TAction::SelectAll) => {
                for n in &s.order {
                    if n.visible {
                        s.selected.insert(n.rel.clone());
                    }
                }
            }
            Some(TAction::ClearSelection) => s.selected.clear(),
            Some(TAction::ClearSession) => s.clear(),
            Some(TAction::UpOneLevel) => {
                for side_path in [&mut s.left, &mut s.right] {
                    if let Some(p) = Path::new(side_path.trim()).parent() {
                        let t = p.to_string_lossy().to_string();
                        if !t.is_empty() {
                            *side_path = t;
                        }
                    }
                }
                if s.compared || !s.left.trim().is_empty() {
                    s.start_compare();
                }
                self.pending_save = true;
            }
            Some(TAction::Refresh) => s.start_compare(),
            Some(TAction::Swap) => {
                std::mem::swap(&mut s.left, &mut s.right);
                if s.compared {
                    s.start_compare();
                }
                self.pending_save = true;
            }
            Some(TAction::Stop) => s.stop(),
            Some(TAction::Legend) => self.show_legend = true,
            Some(
                TAction::Home
                | TAction::SessionsTab
                | TAction::NewSession
                | TAction::OpenSaved(_)
                | TAction::SaveSession
                | TAction::SessionSettings
                | TAction::CloseTab,
            ) => {
                deferred = action;
            }
            Some(TAction::TextTab) => self.tab = Tab::Text,
            Some(TAction::HexTab) => self.tab = Tab::Hex,
            None => {}
        }        if let Some(rel) = open_rel_peek {
            open_rel = Some(rel);
        }

        let mut up_left = false;
        let mut up_right = false;
        let mut browse_left = false;
        let mut browse_right = false;
        let mut rescan = false;
        // Match the geometry of the table below so the path boxes line up:
        // browse starts above the Name column, the box ends where Modified
        // ends, and an equal gap is left for the center column.
        let scroll_w = ui.spacing().scroll.allocated_width();
        let avail_w = ui.available_rect_before_wrap().width() - scroll_w;
        let col_spacing = ui.spacing().item_spacing.x; // matches the table
        let fixed_cols = 72.0 + 116.0 + 30.0 + 72.0 + 116.0;
        let name_w = ((avail_w - fixed_cols - col_spacing * 6.0) / 2.0).max(120.0);
        let path_w = name_w + 152.0; // browse(20) + up(20) + path, aligned to the columns
        let build_side = |ui: &mut egui::Ui, side: &mut String, browse: &mut bool, up: &mut bool, rescan: &mut bool, hint: &str, locked: bool| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if icon_button(ui, &bc.browse).clicked() {
                *browse = true;
            }
            if icon_button(ui, &bc.up).clicked() {
                *up = true;
            }
            let response = ui.add(
                egui::TextEdit::singleline(side)
                    .desired_width(path_w)
                    .interactive(!locked)
                    .hint_text(hint),
            );
            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                *rescan = true;
            }
        };
        ui.horizontal(|ui| {
            build_side(ui, &mut s.left, &mut browse_left, &mut up_left, &mut rescan, "Folder on the left — press Enter to scan", s.locked);
            // Gap so the right group starts exactly above the Right name column.
            ui.add_space(39.0);
            build_side(ui, &mut s.right, &mut browse_right, &mut up_right, &mut rescan, "Folder on the right — press Enter to scan", s.locked);
        });

        if up_left {
            if let Some(p) = Path::new(s.left.trim()).parent() {
                s.left = p.to_string_lossy().to_string();
            }
        }
        if up_right {
            if let Some(p) = Path::new(s.right.trim()).parent() {
                s.right = p.to_string_lossy().to_string();
            }
        }
        if browse_left || browse_right {
            let mut picked = false;
            if browse_left {
                if let Some(folder) = choose_folder(&s.left, "Select the left folder to compare") {
                    s.left = folder.to_string_lossy().to_string();
                    picked = true;
                }
            }
            if browse_right {
                if let Some(folder) = choose_folder(&s.right, "Select the right folder to compare") {
                    s.right = folder.to_string_lossy().to_string();
                    picked = true;
                }
            }
            if picked {
                s.start_compare();
                self.pending_save = true;
            }
        }
        if rescan {
            s.start_compare();
            let l = if s.left.trim().is_empty() { "(empty)" } else { s.left.trim() };
            let r = if s.right.trim().is_empty() { "(empty)" } else { s.right.trim() };
            s.say(format!("Load comparison: {l} <-> {r}"));
            self.pending_save = true;
        } else if (up_left || up_right) && s.compared {
            s.start_compare();
            self.pending_save = true;
        }

        // Comparison options (size/timestamp/contents/tolerance) and the sync
        // preset live in Session Settings and the paths row; the scanning
        // indicator is in the status bar.
        ui.separator();

        if !s.notice.is_empty() {
            ui.colored_label(RED, &s.notice);
        }
        let vis: Vec<&folder::Node> = s.order.iter().filter(|n| n.visible).collect();
        if vis.is_empty() && s.compared && s.notice.is_empty() {
            ui.label("Nothing to show: no files or folders match the view and filters. Check both folder paths above.");
        }
        // Owned row order for the selection handlers, so the borrow of the
        // tree ends before they mutate the session.
        let vis_rels: Vec<String> = vis.iter().map(|n| n.rel.clone()).collect();
        let collapsed = &s.collapsed;
        let sort_col = s.sort_col;
        let sort_asc = s.sort_asc;

        if std::env::var("COMPARE_DEBUG_LAYOUT").is_ok() {
            eprintln!(
                "[layout] avail_before_table={:?} cursor={:?}",
                ui.available_rect_before_wrap(),
                ui.cursor()
            );
        }
        // Keyboard navigation: type-ahead jump (first visible row starting
        // with the typed letters), arrow-key selection, Enter to open/toggle.
        let mut scroll_to_row_idx: Option<usize> = None;
        let typing_elsewhere = ui.ctx().wants_keyboard_input();
        if !typing_elsewhere {
            let now = Instant::now();
            if s
                .typeahead_at
                .map_or(false, |t| now.duration_since(t) > Duration::from_secs(1))
            {
                s.typeahead.clear();
            }
            let (arrow_up, arrow_down, enter, escape) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if escape {
                s.typeahead.clear();
                s.last_clicked = None;
            }
            // Jump only when a NEW character arrived this frame — otherwise
            // the search would re-run every frame and walk the selection to
            // the last match within its 1-second window.
            let mut jumped = false;
            ui.input(|i| {
                for e in &i.events {
                    match e {
                        egui::Event::Text(text) => {
                            s.typeahead.push_str(text);
                            s.typeahead_at = Some(now);
                            jumped = true;
                        }
                        egui::Event::Key {
                            key: egui::Key::Backspace,
                            pressed: true,
                            ..
                        } => {
                            s.typeahead.pop();
                            s.typeahead_at = Some(now);
                            jumped = true;
                        }
                        _ => {}
                    }
                }
            });
            let anchor_idx = s
                .last_clicked
                .as_ref()
                .and_then(|a| vis.iter().position(|n| &n.rel == a));

            // Arrow keys: move the selection one visible row at a time.
            if arrow_up || arrow_down {
                let target = match anchor_idx {
                    Some(i) => {
                        if arrow_up {
                            i.saturating_sub(1)
                        } else {
                            (i + 1).min(vis.len() - 1)
                        }
                    }
                    None => 0,
                };
                if let Some(n) = vis.get(target) {
                    s.selected.clear();
                    s.selected.insert(n.rel.clone());
                    s.last_clicked = Some(n.rel.clone());
                    scroll_to_row_idx = Some(target);
                }
            }

            // Enter: open the selected file / expand-collapse the folder.
            if enter {
                if let Some(i) = anchor_idx {
                    if let Some(n) = vis.get(i) {
                        if n.is_dir {
                            toggle = Some(n.rel.clone());
                        } else {
                            open_rel = Some(n.rel.clone());
                        }
                    }
                }
            }

            // Type-ahead: jump to the next visible row whose name starts with
            // the typed letters, wrapping from the current position.
            // Navigation follows the ALPHABET, not the current sort column,
            // so letter jumps stay predictable.
            let typeahead = s.typeahead.clone();
            if jumped && !typeahead.is_empty() {
                let needle = typeahead.to_lowercase();
                let matches = |name: &str| -> bool { name.to_lowercase().starts_with(&needle) };
                let n_vis = vis.len();
                if n_vis > 0 {
                    let mut alpha: Vec<usize> = (0..n_vis).collect();
                    alpha.sort_by_key(|&i| vis[i].name.to_lowercase());
                    let start = anchor_idx
                        .and_then(|i| alpha.iter().position(|&p| p == i))
                        .map_or(0, |p| (p + 1) % n_vis);
                    for off in 0..n_vis {
                        let idx = alpha[(start + off) % n_vis];
                        if matches(&vis[idx].name) {
                            s.selected.clear();
                            s.selected.insert(vis[idx].rel.clone());
                            s.last_clicked = Some(vis[idx].rel.clone());
                            scroll_to_row_idx = Some(idx);
                            break;
                        }
                    }
                }
            }
        }

        let mut table = TableBuilder::new(ui)
            .id_salt("folder-table-v2")
            .striped(true)

            .sense(Sense::click())
            // Both name columns share the leftover space equally, so the center
            // column stays central as the window resizes; size/modified columns
            // keep fixed widths and just move with the window.
            .column(Column::remainder().resizable(false).at_least(120.0).clip(true))
            .column(Column::exact(72.0))
            .column(Column::exact(116.0))
            .column(Column::exact(30.0))
            .column(Column::remainder().resizable(false).at_least(120.0).clip(true))
            .column(Column::exact(72.0))
            .column(Column::exact(116.0))
        ;
        if let Some(row) = scroll_to_row_idx {
            table = table.scroll_to_row(row, Some(egui::Align::Center));
        }
        table
            .header(18.0, |mut header| {
                let titles = [
                    ("Left name", 2usize),
                    ("Left size", 0),
                    ("Left modified", 1),
                    ("=", 3),
                    ("Right name", 6),
                    ("Right size", 4),
                    ("Right modified", 5),
                ];
                for (t, key) in titles {
                    header.col(|ui| {
                        let cell = ui.max_rect();
                        let id = ui.id().with("sort-header").with(key);
                        if ui.interact(cell, id, Sense::click()).clicked() {
                            header_click = Some(key);
                        }
                        ui.add(egui::Label::new(RichText::new(t).strong()).truncate());
                        if key == sort_col {
                            let tri = if sort_asc { "▲" } else { "▼" };
                            ui.painter().text(
                                egui::pos2(cell.right() - 4.0, cell.center().y),
                                egui::Align2::RIGHT_CENTER,
                                tri,
                                egui::FontId::proportional(10.0),
                                ui.visuals().strong_text_color(),
                            );
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(16.0, vis.len(), |mut row| {
                    let n = vis[row.index()];
                    row.set_selected(s.selected.contains(&n.rel));

                    let (lc, rc) = if n.is_dir {
                        (tint_color(n.left_tint, true), tint_color(n.right_tint, false))
                    } else if n.content == folder::Content::Checking {
                        // Contents still being read in the background: grey.
                        (Some(GRAY), Some(GRAY))
                    } else {
                        side_colors(n.status, n.scanned)
                    };

                    let size_text = |side: &Option<folder::Side>| match side {
                        Some(s) if !s.is_dir => human_size(s.size),
                        _ => String::new(),
                    };
                    let time_text = |side: &Option<folder::Side>| match side.as_ref().and_then(|s| s.modified) {
                        Some(t) => fmt_time(t),
                        None => String::new(),
                    };
                    let name_cell = |ui: &mut egui::Ui, color: Option<Color32>, left: bool| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            ui.add_space(n.depth as f32 * 12.0);
                            if n.is_dir {
                                let tint = if left { n.left_tint } else { n.right_tint };
                                // Expansion is via double-click on the row, not the icon.
                                folder_icon(ui, Some(icons), n.scanned, !collapsed.contains(&n.rel), tint);
                                // Folder names stay white once scanned; gray while loading.
                                let dir_text = if n.scanned { Color32::WHITE } else { GRAY };
                                ui.label(RichText::new(&n.name).color(dir_text));
                            } else {
                                file_icon(ui, color);
                                let text = match color {
                                    Some(c) => RichText::new(&n.name).color(c),
                                    None => RichText::new(&n.name),
                                };
                                ui.label(text);
                            }
                        });
                    };
                    row.col(|ui| {
                        if n.left.is_some() {
                            name_cell(ui, if n.is_dir { None } else { lc }, true);
                        }
                    });
                    row.col(|ui| {
                        let text = size_text(&n.left);
                        match lc {
                            Some(c) => ui.label(RichText::new(text).color(c)),
                            None => ui.label(text),
                        };
                    });
                    row.col(|ui| {
                        let text = time_text(&n.left);
                        match lc {
                            Some(c) => ui.label(RichText::new(text).color(c)),
                            None => ui.label(text),
                        };
                    });
                    row.col(|ui| {
                        let checking = n.content == folder::Content::Checking;
                        let (glyph, color) = if checking {
                            ("?", UNKNOWN)
                        } else {
                            status_glyph(n, ui)
                        };
                        ui.label(RichText::new(glyph).color(color).strong())
                            .on_hover_text(n.status.label());
                    });
                    row.col(|ui| {
                        if n.right.is_some() {
                            name_cell(ui, if n.is_dir { None } else { rc }, false);
                        }
                    });
                    row.col(|ui| {
                        let text = size_text(&n.right);
                        match rc {
                            Some(c) => ui.label(RichText::new(text).color(c)),
                            None => ui.label(text),
                        };
                    });
                    row.col(|ui| {
                        let text = time_text(&n.right);
                        match rc {
                            Some(c) => ui.label(RichText::new(text).color(c)),
                            None => ui.label(text),
                        };
                    });
                    let resp = row.response();
                    if resp.double_clicked() {
                        if n.is_dir {
                            toggle = Some(n.rel.clone());
                        } else {
                            open_rel = Some(n.rel.clone());
                        }
                    } else if resp.clicked() {
                        click = Some((n.rel.clone(), ctrl, shift));
                    }
                });
            });

        if let Some(c) = header_click {
            if s.sort_col == c {
                s.sort_asc = !s.sort_asc;
            } else {
                s.sort_col = c;
                s.sort_asc = true;
            }
            s.refresh();
        }
        if let Some(rel) = toggle {
            // Lazy mode: expanding a folder scans its contents on demand.
            if s.collapsed.contains(&rel) {
                s.ensure_scanned(std::slice::from_ref(&rel));
            }
            if !s.collapsed.remove(&rel) {
                s.collapsed.insert(rel);
            }
            s.refresh();
        }
        if let Some((rel, ctrl, shift)) = click {
            if shift {
                // Shift+click: extend the selection from the last clicked row
                // (added to whatever is already selected).
                let mut added = false;
                if let Some(anchor) = &s.last_clicked {
                    let a = vis_rels.iter().position(|r| r == anchor);
                    let b = vis_rels.iter().position(|r| r == &rel);
                    if let (Some(a), Some(b)) = (a, b) {
                        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                        for r in &vis_rels[lo..=hi] {
                            s.selected.insert(r.clone());
                        }
                        added = true;
                    }
                }
                if !added {
                    s.selected.insert(rel.clone());
                }
                s.last_clicked = Some(rel.clone());
            } else if ctrl {
                if !s.selected.remove(&rel) {
                    s.selected.insert(rel.clone());
                }
                s.last_clicked = Some(rel.clone());
            } else {
                s.selected.clear();
                s.selected.insert(rel.clone());
                s.last_clicked = Some(rel.clone());
            }
        }

        // Ctrl+A: select every visible row (ignored while typing in a field).
        if ctrl
            && !ui.ctx().wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::A))
        {
            for n in &s.order {
                if n.visible {
                    s.selected.insert(n.rel.clone());
                }
            }
        }

        if s.show_ops {
            let title = s.ops_title.clone();
            let mut run = false;
            let mut cancel = false;
            let ctx = ui.ctx().clone();
            egui::Window::new(title)
                .collapsible(false)
                
                .default_size([720.0, 460.0])
                .show(&ctx, |ui| {
                    if s.ops.is_empty() {
                        ui.label("Nothing to do.");
                    }
                    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                        for op in s.ops.iter_mut() {
                            let label = op.describe();
                            ui.checkbox(&mut op.included, label);
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        let n = s.ops.iter().filter(|o| o.included).count();
                        if ui.add_enabled(n > 0, egui::Button::new(format!("Run {n} operation(s)"))).clicked() {
                            run = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if run {
                s.run_ops();
            } else if cancel {
                s.show_ops = false;
                s.ops.clear();
            }
        }

        if self.show_legend {
            let ctx = ui.ctx().clone();
            egui::Window::new("Legend")
                .open(&mut self.show_legend)
                .collapsible(false)
                .resizable(false)
                .show(&ctx, |ui| {
                    let row = |ui: &mut egui::Ui, color: Color32, text: &str| {
                        ui.horizontal(|ui| {
                            ui.colored_label(color, "■");
                            ui.label(text);
                        });
                    };
                    row(ui, ui.visuals().text_color(), "Same (white)");
                    row(ui, GRAY, "Unknown or older (grey while loading)");
                    row(ui, PURPLE, "Orphan — does not exist on the other side");
                    row(ui, RED, "Newer or different");
                    ui.separator();
                    ui.label("Grey loading folders turn white (or purple/red) once the background scan has read their contents.");
                });
        }

        if let Some(rel) = open_rel {
            self.open_pair(&rel);
        }
        match deferred {
            Some(TAction::Home | TAction::SessionsTab) => self.tab = Tab::Sessions,
            Some(TAction::NewSession) => self.new_folder_session(),
            Some(TAction::OpenSaved(i)) => self.open_saved(i),
            Some(TAction::SaveSession) => self.save_active_session(),
            Some(TAction::SessionSettings) => {
                self.settings_ui = Some(SessionSettingsUi::snapshot(&self.folder_sessions[self.active_folder]));
            }
            Some(TAction::CloseTab) => {
                if self.folder_sessions.len() > 1 {
                    self.folder_sessions.remove(self.active_folder);
                    if self.active_folder >= self.folder_sessions.len() {
                        self.active_folder = self.folder_sessions.len() - 1;
                    }
                } else {
                    self.folder_sessions[0].clear();
                }
                self.tab = Tab::Folders;
            }
            _ => {}
        }
    }

    fn folder_bottom(&self, ctx: &egui::Context) {
        let s = &self.folder_sessions[self.active_folder];
        let t = s.side_totals_cache;
        let c = s.counts_cache;
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            if !s.typeahead.is_empty() {
                ui.label(format!("Jump: {}", s.typeahead));
            }
            if s.scanning || s.ops_running() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let what = if s.ops_running() { "Running operations…" } else { "Scanning" };
                    ui.label(format!(
                        "{what}… left {} / right {} entries{}",
                        s.scan_entries[0],
                        s.scan_entries[1],
                        if s.scan_side_done[0] && s.scan_side_done[1] { " (finishing)" } else { "" }
                    ));
                });
            }
            ui.columns(2, |cols| {
                cols[0].label(format!("{} file(s), {}", t[0].0, human_size(t[0].1)));
                cols[1].label(format!("{} file(s), {}", t[1].0, human_size(t[1].1)));
            });
            ui.label(format!(
                "Same: {}   Left newer: {}   Right newer: {}   Different: {}   Left only: {}   Right only: {}",
                c[0], c[1], c[2], c[3], c[4], c[5]
            ));
        });
        egui::TopBottomPanel::bottom("log")
            
            .default_height(110.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                    for line in &s.log {
                        ui.label(line);
                    }
                });
            });
    }

    /// The Session Settings dialog: Specs, Comparison, Handling, Name Filters.
    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(st) = &mut self.settings_ui else { return };
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Session Settings")
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (SettingsTab::Specs, "Specs"),
                        (SettingsTab::Comparison, "Comparison"),
                        (SettingsTab::Handling, "Handling"),
                        (SettingsTab::NameFilters, "Name Filters"),
                    ] {
                        if ui.selectable_label(st.tab == tab, label).clicked() {
                            st.tab = tab;
                        }
                    }
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| match st.tab {
                    SettingsTab::Specs => {
                        ui.label("Left folder:");
                        ui.add(
                            egui::TextEdit::singleline(&mut st.left)
                                .desired_width(f32::INFINITY)
                                .interactive(! st.disable_left),
                        );
                        ui.checkbox(&mut st.disable_left, "Disable editing");
                        ui.label("Right folder:");
                        ui.add(
                            egui::TextEdit::singleline(&mut st.right)
                                .desired_width(f32::INFINITY)
                                .interactive(! st.disable_right),
                        );
                        ui.checkbox(&mut st.disable_right, "Disable editing");
                        ui.label("Description:");
                        ui.add(
                            egui::TextEdit::multiline(&mut st.description)
                                .desired_width(f32::INFINITY)
                                .desired_rows(12),
                        );
                        ui.separator();
                        ui.label(format!("Last modified: {}", st.last_modified));
                    }
                    SettingsTab::Comparison => {
                        ui.strong("Quick tests:");
                        ui.checkbox(&mut st.size, "Compare file size");
                        ui.checkbox(&mut st.time, "Compare timestamps");
                        ui.horizontal(|ui| {
                            ui.add_enabled(
                                st.time,
                                egui::DragValue::new(&mut st.tolerance).range(0..=86_400),
                            );
                            ui.add_enabled(st.time, egui::Label::new("second tolerance"));
                        });
                        ui.checkbox(&mut st.filename_case, "Compare filename case")
                            .on_hover_text("Unchecked: filenames align ignoring case");
                        ui.checkbox(
                            &mut st.align_ext,
                            "Align filenames with different extensions",
                        )
                        .on_hover_text("Checked: readme.md aligns with readme.txt");
                        ui.separator();
                        ui.strong("Requires opening files:");
                        ui.checkbox(&mut st.contents, "Compare contents");
                        ui.checkbox(&mut st.override_quick, "Override quick test results");
                    }
                    SettingsTab::Handling => {
                        ui.strong("Folder handling:");
                        ui.checkbox(
                            &mut st.background_scan,
                            "Automatically scan subfolders in background",
                        )
                        .on_hover_text("Unchecked: only the top level loads; folders are read when expanded");
                        ui.checkbox(
                            &mut st.scan_orphan_top,
                            "Automatically scan top-level orphan subfolders",
                        )
                        .on_hover_text("Scan folders that exist on only one side");
                        ui.checkbox(
                            &mut st.expand_on_load,
                            "Expand subfolders when loading session",
                        );
                        ui.add_enabled(
                            st.expand_on_load,
                            egui::Checkbox::new(&mut st.expand_only_diff, "Only expand subfolders with differences"),
                        );
                    }
                    SettingsTab::NameFilters => {
                        ui.columns(2, |cols| {
                            cols[0].label("Include files:");
                            cols[1].label("Exclude files:");
                            cols[0].add(
                                egui::TextEdit::multiline(&mut st.inc_files)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(10)
                                    .hint_text("*.nfo"),
                            );
                            cols[1].add(
                                egui::TextEdit::multiline(&mut st.exc_files)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(10),
                            );
                            cols[0].label("Include folders:");
                            cols[1].label("Exclude folders:");
                            let mut all = st.inc_dirs.clone(); // read-only in practice
                            cols[0].add(
                                egui::TextEdit::multiline(&mut all)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(10)
                                    .hint_text("*"),
                            );
                            cols[1].add(
                                egui::TextEdit::multiline(&mut st.exc_dirs)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(10),
                            );
                        });
                        ui.weak("Include folders is fixed at *: every folder is scanned unless excluded.");
                    }
                });
                ui.separator();
                ui.columns(2, |cols| {
                    cols[0].label(RichText::new("Use for this view only").weak());
                    cols[1].with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("OK").clicked() {
                            apply = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        if apply {
            let st = self.settings_ui.take().unwrap();
            let s = &mut self.folder_sessions[self.active_folder];
            let opt_change = st.size != s.opts.size
                || st.time != s.opts.time
                || st.contents != s.opts.contents
                || st.override_quick != s.opts.override_quick
                || st.tolerance != s.opts.tolerance_secs
                || st.filename_case != s.opts.filename_case
                || st.align_ext != s.opts.align_ext
                || st.background_scan != s.opts.background_scan
                || st.scan_orphan_top != s.opts.scan_orphan_top
                || st.expand_on_load != s.opts.expand_on_load
                || st.expand_only_diff != s.opts.expand_only_diff;
            s.opts.size = st.size;
            s.opts.time = st.time;
            s.opts.contents = st.contents;
            s.opts.override_quick = st.override_quick;
            s.opts.tolerance_secs = st.tolerance;
            s.opts.filename_case = st.filename_case;
            s.opts.align_ext = st.align_ext;
            s.opts.background_scan = st.background_scan;
            s.opts.scan_orphan_top = st.scan_orphan_top;
            s.opts.expand_on_load = st.expand_on_load;
            s.opts.expand_only_diff = st.expand_only_diff;
            s.masks_text = join_masks(&st.inc_files, &st.exc_files, &st.exc_dirs);
            if !st.disable_left {
                s.left = st.left;
            }
            if !st.disable_right {
                s.right = st.right;
            }
            s.description = st.description;
            if (opt_change || !s.masks_text.is_empty()) && s.compared {
                s.start_compare();
            }
        } else if cancel {
            self.settings_ui = None;
        }
    }

    fn text_form(&mut self, ui: &mut egui::Ui) {
        ui.heading("Text Compare");
        ui.label("Type or paste the full path of each file, or open a pair from the folder view by double-clicking it.");
        ui.horizontal(|ui| {
            ui.label("Left file");
            ui.add(egui::TextEdit::singleline(&mut self.text_form.0).desired_width(420.0));
        });
        ui.horizontal(|ui| {
            ui.label("Right file");
            ui.add(egui::TextEdit::singleline(&mut self.text_form.1).desired_width(420.0));
        });
        if ui.button("Open text compare").clicked() {
            match TextSession::open(Path::new(self.text_form.0.trim()), Path::new(self.text_form.1.trim())) {
                Ok(t) => self.text = Some(t),
                Err(e) => self.folder_sessions[self.active_folder].say(e),
            }
        }
    }

    fn hex_form(&mut self, ui: &mut egui::Ui) {
        ui.heading("Hex Compare");
        ui.label("Type or paste the full path of each file, or open a pair from the folder view by double-clicking it.");
        ui.horizontal(|ui| {
            ui.label("Left file");
            ui.add(egui::TextEdit::singleline(&mut self.hex_form.0).desired_width(420.0));
        });
        ui.horizontal(|ui| {
            ui.label("Right file");
            ui.add(egui::TextEdit::singleline(&mut self.hex_form.1).desired_width(420.0));
        });
        if ui.button("Open hex compare").clicked() {
            match HexSession::open(Path::new(self.hex_form.0.trim()), Path::new(self.hex_form.1.trim())) {
                Ok(h) => self.hex = Some(h),
                Err(e) => self.folder_sessions[self.active_folder].say(e),
            }
        }
    }
}

fn human_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

fn fmt_time(t: std::time::SystemTime) -> String {
    let secs = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => return String::new(),
    };
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, m) = (rem / 3600, (rem % 3600) / 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{d:02}/{mo:02}/{y:04} {h:02}:{m:02}")
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut new_session = false;
        let mut close_folder = None;
        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.selectable_label(self.tab == Tab::Sessions, "Sessions").clicked() {
                    self.tab = Tab::Sessions;
                }
                ui.separator();
                for (i, session) in self.folder_sessions.iter().enumerate() {
                    let title = session_title(session);
                    if ui
                        .selectable_label(self.tab == Tab::Folders && self.active_folder == i, title)
                        .clicked()
                    {
                        self.active_folder = i;
                        self.tab = Tab::Folders;
                    }
                    if ui.small_button("×").on_hover_text("Close comparison").clicked() {
                        close_folder = Some(i);
                    }
                }
                if ui.button("+").on_hover_text("New comparison").clicked() {
                    new_session = true;
                }
                ui.separator();
                ui.add_enabled_ui(self.text.is_some(), |ui| {
                    if ui.selectable_label(self.tab == Tab::Text, "Text Compare").clicked() {
                        self.tab = Tab::Text;
                    }
                });
                ui.add_enabled_ui(self.hex.is_some(), |ui| {
                    if ui.selectable_label(self.tab == Tab::Hex, "Hex Compare").clicked() {
                        self.tab = Tab::Hex;
                    }
                });
                ui.add_enabled_ui(self.media.is_some(), |ui| {
                    if ui.selectable_label(self.tab == Tab::Media, "Media Compare").clicked() {
                        self.tab = Tab::Media;
                    }
                });
                if self.tab == Tab::Text && self.text.is_none() {
                    self.tab = Tab::Folders;
                }
                if self.tab == Tab::Hex && self.hex.is_none() {
                    self.tab = Tab::Folders;
                }
                if self.tab == Tab::Media && self.media.is_none() {
                    self.tab = Tab::Folders;
                }
                if matches!(self.tab, Tab::Text | Tab::Hex | Tab::Media)
                    && ui.button("Close this comparison").clicked()
                {
                    match self.tab {
                        Tab::Text => self.text = None,
                        Tab::Hex => self.hex = None,
                        Tab::Media => self.media = None,
                        _ => {}
                    }
                    // Return to the active folder comparison, not the sessions list.
                    self.tab = Tab::Folders;
                }
            });
        });
        if new_session {
            self.new_folder_session();
        }
        if let Some(i) = close_folder {
            if self.folder_sessions.len() > 1 {
                self.folder_sessions.remove(i);
                if i < self.active_folder {
                    self.active_folder -= 1;
                } else if self.active_folder >= self.folder_sessions.len() {
                    self.active_folder = self.folder_sessions.len() - 1;
                }
                if self.active_folder >= self.folder_sessions.len() {
                    self.active_folder = 0;
                }
                self.tab = Tab::Folders;
            }
        }

        if self.tab == Tab::Folders {
            self.folder_bottom(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Sessions => self.sessions_view(ui),
            Tab::Folders => self.folder_view(ui),
            Tab::Text => match self.text.as_mut() {
                Some(t) => t.ui(ui),
                None => self.text_form(ui),
            },
            Tab::Hex => match self.hex.as_mut() {
                Some(h) => h.ui(ui),
                None => self.hex_form(ui),
            },
            Tab::Media => match self.media.as_ref() {
                Some(m) => media::MediaSession::view(m, ui),
                None => self.hex_form(ui),
            },
        });

        if self.pending_save {
            self.pending_save = false;
            self.save_active_session();
        }

        if self.settings_ui.is_some() {
            self.settings_window(ctx);
        }

        if let Some(path) = self.shot.clone() {
            self.frames += 1;
            ctx.request_repaint();
            if self.frames == 120 && !self.shot_requested {
                self.shot_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            let mut got = None;
            ctx.input(|i| {
                for e in i.raw.events.iter().chain(i.events.iter()) {
                    if let egui::Event::Screenshot { image, .. } = e {
                        got = Some(image.clone());
                    }
                }
            });
            if let Some(img) = got {
                let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                if let Some(parent) = Path::new(&path).parent() {
                    let _ = fs::create_dir_all(parent);
                }
                match image::RgbaImage::from_raw(w, h, img.as_raw().to_vec()) {
                    Some(buf) => {
                        if let Err(e) = buf.save(&path) {
                            eprintln!("Could not save screenshot: {e}");
                        }
                    }
                    None => eprintln!("Screenshot had an unexpected size"),
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icons/Compare-Icon.png")).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Some(egui::IconData {
        width: w,
        height: h,
        rgba: rgba.into_raw(),
    })
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1).cloned());
    let shot_mode = shot.is_some();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Compare")
        .with_app_id("compareapp")
        .with_inner_size([1280.0, 800.0]);
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    if shot_mode {
        viewport = viewport.with_active(false);
    }
    #[cfg(target_os = "windows")]
    {
        if shot_mode {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    {
        if shot_mode {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }

    eframe::run_native(
        "Compare",
        options,
        Box::new(move |cc| {
            // Beyond Compare density: small body text and tighter widgets.
            let mut style = (*cc.egui_ctx.style()).clone();
            style.text_styles = [
                (egui::TextStyle::Heading, egui::FontId::proportional(14.0)),
                (egui::TextStyle::Body, egui::FontId::proportional(11.0)),
                (egui::TextStyle::Button, egui::FontId::proportional(11.0)),
                (egui::TextStyle::Small, egui::FontId::proportional(9.5)),
            ]
            .into();
            // Text must not be selectable: clicks select rows, never words.
            style.interaction.selectable_labels = false;
            cc.egui_ctx.set_style(style);

            // The app's own UI font (Inter, bundled like Tag:Rename), with
            // system fallbacks appended: emoji, then a CJK font, then the
            // symbol/music fonts that cover characters like ♪. The Flatpak
            // sandbox mounts host fonts under /run/host/fonts.
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "inter".to_owned(),
                Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.ttf"))),
            );
            fonts.font_data.insert(
                "inter_semibold".to_owned(),
                Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                if let Some(list) = fonts.families.get_mut(&family) {
                    list.insert(0, "inter".to_owned());
                }
            }
            let cjk_candidates = [
                "/run/host/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/run/host/fonts/noto-cjk/NotoSansCJK-DemiLight.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-DemiLight.ttc",
                "/usr/share/fonts/adobe-source-han-sans/SourceHanSans-Regular.ttc",
                "/usr/share/fonts/TTF/DroidSansFallbackFull.ttf",
            ];
            let mut cjk_loaded = false;
            for path in cjk_candidates {
                if let Ok(bytes) = std::fs::read(path) {
                    fonts.font_data.insert(
                        "cjk-fallback".to_owned(),
                        egui::FontData {
                            font: std::borrow::Cow::Owned(bytes),
                            index: 0,
                            tweak: Default::default(),
                        }
                        .into(),
                    );
                    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                        if let Some(list) = fonts.families.get_mut(&family) {
                            list.push("cjk-fallback".to_owned());
                        }
                    }
                    cjk_loaded = true;
                    break;
                }
            }
            if !cjk_loaded {
                // Scan likely font roots for any CJK-capable font.
                for root in ["/run/host/fonts", "/usr/share/fonts", "/usr/local/share/fonts"] {
                    if cjk_loaded {
                        break;
                    }
                    let Ok(rd) = fs::read_dir(root) else { continue };
                    for entry in rd.flatten() {
                        let name = entry.file_name().to_string_lossy().to_lowercase();
                        if name.contains("cjk") || name.contains("sourcehan") || name.contains("droidsansfallback") {
                            if let Ok(rd2) = fs::read_dir(entry.path()) {
                                for f in rd2.flatten() {
                                    let fname = f.file_name().to_string_lossy().to_lowercase();
                                    if fname.ends_with(".ttc") || fname.ends_with(".ttf") || fname.ends_with(".otf") {
                                        if let Ok(bytes) = fs::read(f.path()) {
                                            fonts.font_data.insert(
                                                "cjk-fallback".to_owned(),
                                                egui::FontData {
                                                    font: std::borrow::Cow::Owned(bytes),
                                                    index: 0,
                                                    tweak: Default::default(),
                                                }
                                                .into(),
                                            );
                                            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                                                if let Some(list) = fonts.families.get_mut(&family) {
                                                    list.push("cjk-fallback".to_owned());
                                                }
                                            }
                                            cjk_loaded = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        if cjk_loaded {
                            break;
                        }
                    }
                }
            }
            // Cover every script: load all Noto Sans regular fonts found on
            // the system as fallbacks (some library folders use glitch-art
            // names mixing Braille, Tibetan, Georgian, Tamil, Lao, Bengali,
            // Arabic and more).
            let mut script_fonts: Vec<String> = Vec::new();
            for root in ["/run/host/fonts/noto", "/usr/share/fonts/noto"] {
                if let Ok(rd) = fs::read_dir(root) {
                    for entry in rd.flatten() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if name.starts_with("NotoSans")
                            && name.ends_with("-Regular.ttf")
                            && !name.contains("UI-")
                        {
                            script_fonts.push(entry.path().to_string_lossy().to_string());
                        }
                    }
                }
            }
            script_fonts.sort();
            script_fonts.dedup();
            for (i, path) in script_fonts.into_iter().enumerate() {
                if let Ok(bytes) = fs::read(&path) {
                    let key = format!("noto-script-{i}");
                    fonts.font_data.insert(
                        key.clone(),
                        egui::FontData {
                            font: std::borrow::Cow::Owned(bytes),
                            index: 0,
                            tweak: Default::default(),
                        }
                        .into(),
                    );
                    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                        list.push(key);
                    }
                }
            }
            // Symbol coverage for characters like ♪ ♫ ☆ that neither Inter nor
            // the CJK fonts contain.
            let symbol_candidates = [
                "/run/host/fonts/noto/NotoMusic-Regular.ttf",
                "/usr/share/fonts/noto/NotoMusic-Regular.ttf",
                "/run/host/fonts/noto/NotoSansSymbols-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
                "/run/host/fonts/noto/NotoSansSymbols2-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
            ];
            for (i, path) in symbol_candidates.iter().enumerate() {
                if let Ok(bytes) = fs::read(path) {
                    let key = format!("noto-symbol-{i}");
                    fonts.font_data.insert(
                        key.clone(),
                        egui::FontData {
                            font: std::borrow::Cow::Owned(bytes),
                            index: 0,
                            tweak: Default::default(),
                        }
                        .into(),
                    );
                    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                        list.push(key);
                    }
                }
            }
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(App::new(shot)))
        }),
    )
}
