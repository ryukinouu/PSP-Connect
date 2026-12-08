//! The Win32 window, drawn with Direct2D and DirectWrite in psp-projector's style: a dark
//! background, a top bar with a status dot and the menu button, centred cards with one blue
//! action button, and short messages ("toasts") along the bottom.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use pspconnect::console::{open_log_file, say};
use pspconnect::driver::local_time;
use pspconnect::engine::{Command, Engine, Phase, Status};
use pspconnect::psp;
use pspconnect::server::{data_dir, Target};
use pspconnect::setup::PluginState;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, UpdateWindow, ValidateRect};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    FindWindowW, GetClientRect, GetMessageW, IsIconic, KillTimer, LoadCursorW, LoadIconW, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, IDC_ARROW, IDYES, MB_ICONERROR, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_OK, MB_YESNO, MF_GRAYED, MF_SEPARATOR, MF_STRING, MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_RESTORE, SW_SHOWDEFAULT, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP,
    WM_CAPTURECHANGED, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use windows_numerics::Vector2;

use crate::view::{self, Action, Card, Dot, Row};

const CLASS: PCWSTR = w!("PSP-Connect.Window");
const TITLE: PCWSTR = w!("PSP-Connect");
/// The engine's status changed.
const WM_APP_STATUS: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const TIMER: usize = 1;
const TOAST_TIME: Duration = Duration::from_millis(2600);
const GLYPH_SETTINGS: &str = "\u{E713}";

const ID_STATUS_PAGE: usize = 10;
const ID_SERVER_LOG: usize = 11;
const ID_SETUP: usize = 12;
const ID_GIVE_BACK: usize = 13;
const ID_DRIVER: usize = 14;
const ID_LOGS: usize = 15;
const ID_ABOUT: usize = 16;

type Rgb = (f32, f32, f32);
const BACKGROUND: Rgb = (0.035, 0.035, 0.043);
const WHITE: Rgb = (1.0, 1.0, 1.0);
const BLACK: Rgb = (0.0, 0.0, 0.0);
const GREEN: Rgb = (0.30, 0.85, 0.45);
const GREY: Rgb = (0.60, 0.60, 0.62);
const AMBER: Rgb = (0.98, 0.75, 0.25);
const BLUE: Rgb = (0.22, 0.50, 0.96);
const BLUE_HOT: Rgb = (0.30, 0.58, 1.0);
const BLUE_DOWN: Rgb = (0.16, 0.42, 0.86);
const TOAST: Rgb = (0.08, 0.08, 0.09);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Action,
    Menu,
}

struct Fonts {
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    bar: IDWriteTextFormat,
    button: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    row: IDWriteTextFormat,
    row_bold: IDWriteTextFormat,
    row_right: IDWriteTextFormat,
    row_center: IDWriteTextFormat,
}

fn make_fonts(dw: &IDWriteFactory, scale: f32) -> windows::core::Result<Fonts> {
    let format = |family: PCWSTR,
                  size: f32,
                  weight: DWRITE_FONT_WEIGHT,
                  align: DWRITE_TEXT_ALIGNMENT,
                  para: DWRITE_PARAGRAPH_ALIGNMENT,
                  one_line: bool|
     -> windows::core::Result<IDWriteTextFormat> {
        unsafe {
            let f = dw.CreateTextFormat(
                family,
                None::<&IDWriteFontCollection>,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size * scale,
                w!(""),
            )?;
            f.SetTextAlignment(align)?;
            f.SetParagraphAlignment(para)?;
            if one_line {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let sign = dw.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                f.SetTrimming(&trim, &sign)?;
            }
            Ok(f)
        }
    };
    let ui = w!("Segoe UI");
    let (c, l, r) = (DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING);
    let (n, m) = (DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let (normal, semi) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    Ok(Fonts {
        title: format(ui, 24.0, semi, c, n, false)?,
        body: format(ui, 15.0, normal, c, n, false)?,
        bar: format(ui, 13.0, normal, l, m, true)?,
        button: format(ui, 14.0, semi, c, m, true)?,
        icon: format(w!("Segoe MDL2 Assets"), 16.0, normal, c, m, true)?,
        row: format(ui, 14.0, normal, l, m, true)?,
        row_bold: format(ui, 14.0, semi, l, m, true)?,
        row_right: format(ui, 13.0, normal, r, m, true)?,
        row_center: format(ui, 14.0, normal, c, m, true)?,
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

/// One frame's drawing: the render target, the brush, the fonts and the clickable areas.
struct Painter<'a> {
    rt: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    dw: &'a IDWriteFactory,
    f: &'a Fonts,
    scale: f32,
    cw: f32,
    ch: f32,
    hot: Hit,
    down: Hit,
    hits: Vec<(Hit, D2D_RECT_F)>,
}

impl Painter<'_> {
    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    fn color(&self, c: Rgb, a: f32) {
        unsafe { self.brush.SetColor(&D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a }) }
    }

    fn fill(&self, rc: D2D_RECT_F) {
        unsafe { self.rt.FillRectangle(&rc, self.brush) }
    }

    fn round(&self, rc: D2D_RECT_F, radius: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: rc, radiusX: radius, radiusY: radius };
        unsafe { self.rt.FillRoundedRectangle(&rr, self.brush) }
    }

    fn dot(&self, x: f32, y: f32, radius: f32) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
        unsafe { self.rt.FillEllipse(&e, self.brush) }
    }

    fn text(&self, s: &str, f: &IDWriteTextFormat, rc: D2D_RECT_F) {
        if s.is_empty() || rc.right <= rc.left {
            return;
        }
        unsafe {
            self.rt.DrawText(&wide(s), f, &rc, self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn metrics(&self, s: &str, f: &IDWriteTextFormat, width: f32) -> DWRITE_TEXT_METRICS {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if let Ok(layout) = self.dw.CreateTextLayout(&wide(s), f, width.max(1.0), 100_000.0) {
                let _ = layout.GetMetrics(&mut m);
            }
        }
        m
    }

    /// Height of `s` wrapped to `width`.
    fn height(&self, s: &str, f: &IDWriteTextFormat, width: f32) -> f32 {
        if s.is_empty() {
            0.0
        } else {
            self.metrics(s, f, width).height.ceil()
        }
    }

    fn width(&self, s: &str, f: &IDWriteTextFormat) -> f32 {
        self.metrics(s, f, 100_000.0).widthIncludingTrailingWhitespace.ceil()
    }

    fn icon_button(&mut self, id: Hit, glyph: &str, x: f32, y: f32, size: f32) {
        let rc = rect(x, y, x + size, y + size);
        self.hits.push((id, rc));
        if self.hot == id || self.down == id {
            self.color(WHITE, if self.down == id { 0.28 } else { 0.16 });
            self.round(rc, self.px(6.0));
        }
        self.color(WHITE, 0.95);
        self.text(glyph, &self.f.icon, rc);
    }

    fn button(&mut self, label: &str, top: f32) {
        let (bw, bh) = (self.px(190.0), self.px(38.0));
        let rc = rect((self.cw - bw) / 2.0, top, (self.cw + bw) / 2.0, top + bh);
        self.hits.push((Hit::Action, rc));
        let c = if self.down == Hit::Action {
            BLUE_DOWN
        } else if self.hot == Hit::Action {
            BLUE_HOT
        } else {
            BLUE
        };
        self.color(c, 1.0);
        self.round(rc, self.px(6.0));
        self.color(WHITE, 1.0);
        self.text(label, &self.f.button, rc);
    }

    fn column(&self) -> (f32, f32) {
        let w = (self.cw - self.px(32.0)).min(self.px(620.0)).max(self.px(120.0));
        ((self.cw - w) / 2.0, w)
    }

    fn bar(&mut self, st: &Status) {
        let bar_h = self.px(48.0);
        let btn = self.px(34.0);
        let margin = self.px(8.0);
        // A soft dark fade, as in psp-projector.
        let bands = 12;
        for i in 0..bands {
            let (t0, t1) = (i as f32 / bands as f32, (i + 1) as f32 / bands as f32);
            self.color(BLACK, 0.72 * (1.0 - t0) * (1.0 - t0));
            self.fill(rect(0.0, t0 * bar_h * 1.5, self.cw, t1 * bar_h * 1.5));
        }
        let x = self.cw - margin - btn;
        self.icon_button(Hit::Menu, GLYPH_SETTINGS, x, (bar_h - btn) / 2.0, btn);

        let dot_x = margin + self.px(10.0);
        self.color(
            match view::dot(&st.phase) {
                Dot::Green => GREEN,
                Dot::Grey => GREY,
                Dot::Amber => AMBER,
            },
            1.0,
        );
        self.dot(dot_x, bar_h / 2.0, self.px(4.5));
        self.color(WHITE, 0.95);
        let left = dot_x + self.px(14.0);
        self.text(&view::bar_text(st), &self.f.bar, rect(left, 0.0, (x - self.px(4.0)).max(left), bar_h));
    }

    fn card(&mut self, card: &Card, notice: Option<&str>) {
        let (x, w) = self.column();
        let title_h = if card.title.is_empty() { 0.0 } else { self.height(&card.title, &self.f.title, w) + self.px(14.0) };
        let body_h = if card.body.is_empty() { 0.0 } else { self.height(&card.body, &self.f.body, w) + self.px(6.0) };
        let notice_h = notice.map(|n| self.height(n, &self.f.body, w) + self.px(16.0)).unwrap_or(0.0);
        let action_h = if card.action.is_some() { self.px(58.0) } else { 0.0 };
        let mut y = self.px(52.0).max((self.ch - (title_h + body_h + notice_h + action_h)) / 2.0);

        self.color(WHITE, 0.96);
        self.text(&card.title, &self.f.title, rect(x, y, x + w, y + title_h));
        y += title_h;
        self.color(WHITE, 0.72);
        self.text(&card.body, &self.f.body, rect(x, y, x + w, y + body_h));
        y += body_h;
        if let Some(n) = notice {
            self.color(AMBER, 0.95);
            self.text(n, &self.f.body, rect(x, y + self.px(10.0), x + w, y + notice_h));
            y += notice_h;
        }
        if let Some((label, _)) = card.action {
            self.button(label, y + self.px(14.0));
        }
    }

    fn connected(&mut self, st: &Status) {
        let Phase::Connected(s) = &st.phase else { return };
        let (title, body) = view::connected_text(s);
        let mut rows = view::rows(st);
        let (x, w) = self.column();
        let title_h = self.height(&title, &self.f.title, w) + self.px(14.0);
        let body_h = self.height(&body, &self.f.body, w) + self.px(6.0);
        let (row_h, pad, gap) = (self.px(28.0), self.px(12.0), self.px(20.0));

        // As many rows as fit between the bar and the toasts.
        let room = self.ch - self.px(52.0) - self.px(64.0) - title_h - body_h - gap - 2.0 * pad;
        let fit = (room / row_h).floor().max(0.0) as usize;
        if rows.len() > fit {
            let more = rows.len() - fit.saturating_sub(1);
            rows.truncate(fit.saturating_sub(1));
            if fit > 0 {
                rows.push(Row::Note(format!("\u{2026} and {more} more")));
            }
        }
        let panel_h = if rows.is_empty() { 0.0 } else { rows.len() as f32 * row_h + 2.0 * pad };
        let total = title_h + body_h + if panel_h > 0.0 { gap + panel_h } else { 0.0 };
        let mut y = self.px(52.0).max((self.ch - total) / 2.0);

        self.color(WHITE, 0.96);
        self.text(&title, &self.f.title, rect(x, y, x + w, y + title_h));
        y += title_h;
        self.color(WHITE, 0.72);
        self.text(&body, &self.f.body, rect(x, y, x + w, y + body_h));
        y += body_h;
        if panel_h <= 0.0 {
            return;
        }
        y += gap;
        self.color(WHITE, 0.05);
        self.round(rect(x, y, x + w, y + panel_h), self.px(8.0));
        let (left, right) = (x + pad + self.px(4.0), x + w - pad - self.px(4.0));
        let indent = left + self.px(14.0);
        let name_w = self.px(150.0).min((right - indent) * 0.4);
        let mut ry = y + pad;
        for row in &rows {
            let line = |l: f32, r: f32| rect(l, ry, r.max(l), ry + row_h);
            match row {
                Row::Game(name, count) => {
                    let count_w = self.px(96.0);
                    self.color(WHITE, 0.95);
                    self.text(name, &self.f.row_bold, line(left, right - count_w));
                    self.color(WHITE, 0.55);
                    self.text(count, &self.f.row_right, line(right - count_w, right));
                }
                Row::Room(name, players) => {
                    self.color(WHITE, 0.55);
                    self.text(name, &self.f.row, line(indent, indent + name_w));
                    self.color(WHITE, 0.88);
                    self.text(players, &self.f.row, line(indent + name_w + self.px(10.0), right));
                }
                Row::Lobby(t) => {
                    self.color(WHITE, 0.55);
                    self.text(t, &self.f.row, line(indent, right));
                }
                Row::Note(t) => {
                    self.color(WHITE, 0.55);
                    self.text(t, &self.f.row_center, line(left, right));
                }
            }
            ry += row_h;
        }
    }

    fn toast(&self, t: &str) {
        let h = self.px(34.0);
        let w = (self.width(t, &self.f.button) + self.px(36.0)).min(self.cw - self.px(24.0));
        let rc = rect((self.cw - w) / 2.0, self.ch - h - self.px(22.0), (self.cw + w) / 2.0, self.ch - self.px(22.0));
        self.color(TOAST, 0.88);
        self.round(rc, h / 2.0);
        self.color(WHITE, 0.96);
        self.text(t, &self.f.button, rc);
    }
}

struct App {
    hwnd: HWND,
    engine: Option<Engine>,
    st: Status,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    fonts: Option<Fonts>,
    scale: f32,
    cw: f32,
    ch: f32,
    hits: Vec<(Hit, D2D_RECT_F)>,
    hot: Hit,
    down: Hit,
    tracking: bool,
    toasts: VecDeque<String>,
    toast: Option<(String, Instant)>,
    last_redraw: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, unless it does not exist yet or is in use (a message sent while
/// handling another one).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut app) => app.as_mut().map(f),
        Err(_) => None,
    })
}

impl App {
    fn redraw(&mut self) {
        self.last_redraw = Instant::now();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn discard_target(&mut self) {
        self.rt = None;
        self.brush = None;
    }

    fn ensure_target(&mut self) -> bool {
        if self.rt.is_some() && self.brush.is_some() {
            return true;
        }
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U { width: self.cw as u32, height: self.ch as u32 },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        unsafe {
            let Ok(rt) = self.d2d.CreateHwndRenderTarget(&props, &hprops) else { return false };
            let Ok(brush) = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None) else {
                return false;
            };
            self.rt = Some(rt);
            self.brush = Some(brush);
        }
        true
    }

    fn paint(&mut self) {
        if !self.ensure_target() {
            return;
        }
        if self.fonts.is_none() {
            self.fonts = make_fonts(&self.dw, self.scale).ok();
        }
        let (Some(rt), Some(brush), Some(fonts)) = (self.rt.clone(), self.brush.clone(), self.fonts.as_ref()) else {
            return;
        };
        let mut p = Painter {
            rt: &rt,
            brush: &brush,
            dw: &self.dw,
            f: fonts,
            scale: self.scale,
            cw: self.cw,
            ch: self.ch,
            hot: self.hot,
            down: self.down,
            hits: Vec::new(),
        };
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: BACKGROUND.0, g: BACKGROUND.1, b: BACKGROUND.2, a: 1.0 }));
        }
        match view::card(&self.st) {
            Some(card) => p.card(&card, self.st.notice.as_deref()),
            None => p.connected(&self.st),
        }
        if let Some((t, _)) = &self.toast {
            p.toast(t);
        }
        p.bar(&self.st);
        let hits = std::mem::take(&mut p.hits);
        let drawn = unsafe { rt.EndDraw(None, None) };
        self.hits = hits;
        if drawn.is_err() {
            self.discard_target();
        }
    }

    fn resize(&mut self, w: u32, h: u32) {
        self.cw = w.max(1) as f32;
        self.ch = h.max(1) as f32;
        if let Some(rt) = &self.rt {
            if unsafe { rt.Resize(&D2D_SIZE_U { width: w.max(1), height: h.max(1) }) }.is_err() {
                self.discard_target();
            }
        }
        self.redraw();
    }

    /// Takes the engine's news.
    fn pull(&mut self) {
        if let Some(engine) = &self.engine {
            let mut st = engine.poll();
            self.toasts.extend(st.toasts.drain(..));
            self.st = st;
        }
        self.next_toast();
        self.redraw();
    }

    /// Shows the next toast once the current one has had its time. True if that changed anything.
    fn next_toast(&mut self) -> bool {
        let done = self.toast.as_ref().is_none_or(|(_, since)| since.elapsed() >= TOAST_TIME);
        if !done {
            return false;
        }
        let next = self.toasts.pop_front().map(|t| (t, Instant::now()));
        let changed = next.is_some() || self.toast.is_some();
        self.toast = next;
        changed
    }

    fn on_timer(&mut self) {
        let mut dirty = self.next_toast();
        // The minutes in the bar while connected.
        if matches!(self.st.phase, Phase::Connected(_)) && self.last_redraw.elapsed() >= Duration::from_secs(10) {
            dirty = true;
        }
        if dirty {
            self.redraw();
        }
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        self.hits
            .iter()
            .find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|(h, _)| *h)
            .unwrap_or(Hit::None)
    }

    fn hit_rect(&self, id: Hit) -> Option<D2D_RECT_F> {
        self.hits.iter().find(|(h, _)| *h == id).map(|(_, r)| *r)
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
        }
        let hot = self.hit(x, y);
        if hot != self.hot {
            self.hot = hot;
            self.redraw();
        }
    }

    fn press(&mut self, x: f32, y: f32) -> bool {
        let id = self.hit(x, y);
        if id == Hit::None {
            return false;
        }
        self.down = id;
        self.redraw();
        true
    }

    /// The button clicked, if the mouse went down and up on the same one.
    fn release(&mut self, x: f32, y: f32) -> Option<Hit> {
        let was = self.down;
        self.down = Hit::None;
        self.redraw();
        let id = self.hit(x, y);
        (was != Hit::None && was == id).then_some(id)
    }

    fn action(&self) -> Option<Action> {
        view::card(&self.st).and_then(|c| c.action).map(|(_, a)| a)
    }

    fn send(&self, c: Command) {
        if let Some(e) = &self.engine {
            e.send(c);
        }
    }

    fn run(&self, a: Action) {
        self.send(match a {
            Action::SetUpPsp => Command::SetUpPsp,
            Action::InstallDriver => Command::InstallDriver,
            Action::RetryServer => Command::RetryServer,
        });
    }
}

fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}

fn mouse_xy(lp: LPARAM) -> (f32, f32) {
    let v = lp.0 as usize;
    (loword(v) as u16 as i16 as f32, hiword(v) as u16 as i16 as f32)
}

fn open(hwnd: HWND, what: &str) {
    unsafe {
        ShellExecuteW(Some(hwnd), w!("open"), &HSTRING::from(what), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn message(hwnd: Option<HWND>, text: &str, caption: &str, style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> bool {
    unsafe { MessageBoxW(hwnd, &HSTRING::from(text), &HSTRING::from(caption), style) == IDYES }
}

fn about(hwnd: HWND) {
    let text = format!(
        "PSP-Connect {}\n\n\
         PSP ad hoc multiplayer over the internet. The PSP talks to this PC through the USB cable, \
         and PSP-Connect takes its games' ad hoc play to an aemu game server.\n\n\
         Needs a PSP with the ARK-4 custom firmware.\n\n\
         PSP-Connect is free software under the GNU GPL, version 3 or later. It includes aemu \
         (its ad hoc modules and the aemu_postoffice server) by Kethen and contributors.",
        env!("CARGO_PKG_VERSION")
    );
    message(Some(hwnd), &text, "About PSP-Connect", MB_OK | MB_ICONINFORMATION);
}

/// The right-click (and settings button) menu. Runs without holding the app: the menu has
/// its own message loop, which paints the window.
fn show_menu(hwnd: HWND, at: POINT) {
    let Some(st) = with_app(|a| a.st.clone()) else { return };
    let stick = match &st.phase {
        Phase::MemoryStick(m) => Some(m.clone()),
        _ => None,
    };
    let id = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, label: &str, enabled: bool| {
            let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(label));
        };
        let separator = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        };
        add(0, &format!("Game server: {}", st.server), false);
        if st.status_page.is_some() {
            add(ID_STATUS_PAGE, "Open the server's status page", true);
        }
        if st.server_log.is_some() {
            add(ID_SERVER_LOG, "Open the server's log", true);
        }
        separator();
        add(ID_SETUP, "Set up PSP", stick.as_ref().is_some_and(|m| m.embedded && !m.ready()));
        add(
            ID_GIVE_BACK,
            "Switch PSP-Connect off on the PSP\u{2026}",
            stick.as_ref().is_some_and(|m| m.plugin == PluginState::Enabled || !m.restorable.is_empty()),
        );
        add(ID_DRIVER, "Set up USB driver", matches!(st.phase, Phase::DriverNeeded { .. }));
        separator();
        add(ID_LOGS, "Open log folder", true);
        add(ID_ABOUT, "About PSP-Connect", true);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        id
    };
    match id {
        ID_STATUS_PAGE => {
            if let Some(url) = &st.status_page {
                open(hwnd, url);
            }
        }
        ID_SERVER_LOG => {
            if let Some(log) = &st.server_log {
                open(hwnd, &log.display().to_string());
            }
        }
        ID_SETUP => {
            with_app(|a| a.send(Command::SetUpPsp));
        }
        ID_GIVE_BACK => {
            let Some(m) = stick else { return };
            let names = m.restorable.join(", ");
            let text = if names.is_empty() {
                "PSP-Connect's plugin will be switched off in PLUGINS.TXT, so its games stay off the USB port.\n\n\
                 To use PSP-Connect again, choose Set up PSP.\n\nSwitch it off?"
                    .to_string()
            } else {
                format!(
                    "PSP-Connect's plugin will be switched off in PLUGINS.TXT, and {names} switched back on, \
                     as it was before PSP-Connect set up this PSP.\n\n\
                     To use PSP-Connect again, choose Set up PSP.\n\nSwitch it off?"
                )
            };
            if message(Some(hwnd), &text, "PSP-Connect", MB_YESNO | MB_ICONQUESTION) {
                with_app(|a| a.send(Command::GiveUsbBack));
            }
        }
        ID_DRIVER => {
            with_app(|a| a.send(Command::InstallDriver));
        }
        ID_LOGS => open(hwnd, &data_dir().display().to_string()),
        ID_ABOUT => about(hwnd),
        _ => {}
    }
}

fn clicked(hwnd: HWND, id: Hit) {
    match id {
        Hit::Action => {
            with_app(|a| {
                if let Some(action) = a.action() {
                    a.run(action);
                }
            });
        }
        Hit::Menu => {
            let Some(Some(r)) = with_app(|a| a.hit_rect(Hit::Menu)) else { return };
            let mut p = POINT { x: r.left as i32, y: r.bottom as i32 };
            unsafe {
                let _ = ClientToScreen(hwnd, &mut p);
            }
            show_menu(hwnd, p);
        }
        Hit::None => {}
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            with_app(App::paint);
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let v = lp.0 as usize;
            with_app(|a| a.resize(loword(v), hiword(v)));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = hiword(wp.0) as f32;
            with_app(|a| {
                a.scale = dpi / 96.0;
                a.fonts = None;
            });
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            let mm = &mut *(lp.0 as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: (460.0 * s) as i32, y: (340.0 * s) as i32 };
            LRESULT(0)
        }
        WM_TIMER => {
            with_app(App::on_timer);
            LRESULT(0)
        }
        WM_APP_STATUS => {
            with_app(App::pull);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lp);
            with_app(|a| a.mouse_move(x, y));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|a| {
                a.tracking = false;
                if a.hot != Hit::None {
                    a.hot = Hit::None;
                    a.redraw();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lp);
            if with_app(|a| a.press(x, y)) == Some(true) {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lp);
            let id = with_app(|a| a.release(x, y)).flatten();
            let _ = ReleaseCapture();
            if let Some(id) = id {
                clicked(hwnd, id);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_app(|a| {
                if a.down != Hit::None {
                    a.down = Hit::None;
                    a.redraw();
                }
            });
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            let v = lp.0 as usize;
            let mut p = POINT { x: loword(v) as u16 as i16 as i32, y: hiword(v) as u16 as i16 as i32 };
            if p.x == -1 && p.y == -1 {
                // From the keyboard.
                p = POINT { x: 20, y: 20 };
                let _ = ClientToScreen(hwnd, &mut p);
            }
            show_menu(hwnd, p);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wp.0 == VK_RETURN.0 as usize || wp.0 == VK_SPACE.0 as usize {
                with_app(|a| {
                    if let Some(action) = a.action() {
                        a.run(action);
                    }
                });
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TIMER);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// What the window shows: the engine's work, or a demo screen.
enum Start {
    Engine(Target),
    Demo(Status, Option<&'static str>),
}

const USAGE: &str = "Usage: PSP-Connect.exe [--server HOST] [--demo SCREEN]";

fn parse_args(args: &[String]) -> Result<Start, String> {
    let mut start = Start::Engine(Target::Local);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--server" => match it.next() {
                Some(h) if !h.is_empty() => start = Start::Engine(Target::Remote(h.clone())),
                _ => return Err(format!("--server needs a host name or address.\n\n{USAGE}")),
            },
            "--demo" => match it.next().and_then(|s| crate::demo::status(s)) {
                Some((st, toast)) => start = Start::Demo(st, toast),
                None => return Err(format!("--demo needs one of: {}.\n\n{USAGE}", crate::demo::SCREENS)),
            },
            other => return Err(format!("Unknown option {other}.\n\n{USAGE}")),
        }
    }
    Ok(start)
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    // The elevated driver setup (psp::setup_winusb starts this program again for it).
    if args.get(1).map(String::as_str) == Some("--install-driver") {
        std::process::exit(psp::helper_main(&args));
    }
    let start = match parse_args(&args[1..]) {
        Ok(s) => s,
        Err(e) => {
            message(None, &e, "PSP-Connect", MB_OK | MB_ICONERROR);
            std::process::exit(2);
        }
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if matches!(start, Start::Demo(..)) {
        if let Err(e) = run(start) {
            message(None, &format!("PSP-Connect could not open its window: {e}"), "PSP-Connect", MB_OK | MB_ICONERROR);
        }
        return;
    }
    unsafe {
        // One window is enough (two would fight over the PSP and the server's ports): a
        // second start brings the first forward.
        let _once = CreateMutexW(None, true, w!("PSP-Connect.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(CLASS, PCWSTR::null()) {
                if IsIconic(other).as_bool() {
                    let _ = ShowWindow(other, SW_RESTORE);
                }
                let _ = SetForegroundWindow(other);
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let log = open_log_file(data_dir().join("PSP-Connect.log"));
    say(&format!("==================== {} ====================", local_time()));
    if let Some(path) = log {
        say(&format!("Log: {}", path.display()));
    }
    if let Err(e) = run(start) {
        say(&format!("The window could not start: {e}"));
        message(None, &format!("PSP-Connect could not open its window: {e}"), "PSP-Connect", MB_OK | MB_ICONERROR);
        std::process::exit(1);
    }
}

fn run(start: Start) -> windows::core::Result<()> {
    unsafe {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let inst = HINSTANCE(GetModuleHandleW(PCWSTR::null())?.0);
        let icon = LoadIconW(Some(inst), PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: inst,
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let style = WS_OVERLAPPEDWINDOW;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            TITLE,
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(inst),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd).max(96);
        let scale = dpi as f32 / 96.0;
        let mut rc = RECT { left: 0, top: 0, right: (760.0 * scale) as i32, bottom: (500.0 * scale) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE::default(), dpi);
        let _ = SetWindowPos(hwnd, None, 0, 0, rc.right - rc.left, rc.bottom - rc.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        // A dark title bar, where Windows supports it (DWMWA_USE_IMMERSIVE_DARK_MODE).
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const i32 as *const c_void, 4);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);

        let raw = hwnd.0 as isize;
        let (engine, st, toast) = match start {
            Start::Engine(target) => {
                let engine = Engine::start(
                    target,
                    Box::new(move || {
                        let _ = PostMessageW(Some(HWND(raw as *mut c_void)), WM_APP_STATUS, WPARAM(0), LPARAM(0));
                    }),
                );
                let st = engine.poll();
                (Some(engine), st, None)
            }
            // A demo's toast stays up.
            Start::Demo(st, toast) => (None, st, toast.map(|t| (t.to_string(), Instant::now() + Duration::from_secs(3600)))),
        };
        APP.with(|cell| {
            *cell.borrow_mut() = Some(App {
                hwnd,
                engine,
                st,
                d2d,
                dw,
                rt: None,
                brush: None,
                fonts: None,
                scale,
                cw: (client.right - client.left).max(1) as f32,
                ch: (client.bottom - client.top).max(1) as f32,
                hits: Vec::new(),
                hot: Hit::None,
                down: Hit::None,
                tracking: false,
                toasts: VecDeque::new(),
                toast,
                last_redraw: Instant::now(),
            })
        });
        SetTimer(Some(hwnd), TIMER, 250, None);
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let app = APP.with(|cell| cell.borrow_mut().take());
        if let Some(mut app) = app {
            if let Some(engine) = app.engine.take() {
                engine.stop();
            }
        }
    }
    Ok(())
}
