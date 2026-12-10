//! The Win32 window, drawn with Direct2D and DirectWrite in psp-projector's style: a dark
//! background, a top bar with a status dot and the menu button, centred cards with one blue
//! action button, a panel along the bottom while hosting or joining, and short messages
//! ("toasts") above it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use pspconnect::console::{open_log_file, say};
use pspconnect::driver::local_time;
use pspconnect::engine::{Command, Engine, Phase, Status};
use pspconnect::friends::{self, Do, Friends, Status as FStatus};
use pspconnect::net::{self, Mode, NetStatus, HOST_PORT};
use pspconnect::psp;
use pspconnect::server::data_dir;
use pspconnect::setup::PluginState;
use pspconnect_tunnel::code::JoinCode;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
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
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, InvalidateRect, SetBkColor, SetTextColor, UpdateWindow,
    ValidateRect, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    FindWindowW, GetClientRect, GetMessageW, GetParent, GetWindowTextW, IsIconic, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow, TrackPopupMenu, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, ES_AUTOHSCROLL, ES_CENTER, ES_UPPERCASE, HMENU, IDC_ARROW, IDNO, IDYES,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MB_YESNOCANCEL, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_RESTORE, SW_SHOW, SW_SHOWDEFAULT, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_CONTEXTMENU, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER,
    WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_TABSTOP, FlashWindowEx, FLASHWINFO, FLASHW_TIMERNOFG,
    FLASHW_TRAY, GetForegroundWindow, WM_MOUSEWHEEL,
};
use windows_numerics::Vector2;

use crate::demo::Demo;
use crate::view::{self, Action, Card, Dot, Footer, Row};

#[path = "friends_paint.rs"]
mod friends_paint;

const CLASS: PCWSTR = w!("PSP-Connect.Window");
const TITLE: PCWSTR = w!("PSP-Connect");
/// The engine's status changed.
const WM_APP_STATUS: u32 = WM_APP + 1;
/// Enter or Esc in the join code box (wParam: the key).
const WM_APP_ENTRY_KEY: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const TIMER: usize = 1;
const TOAST_TIME: Duration = Duration::from_millis(2600);
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_FRIENDS: &str = "\u{E716}";

const ID_STATUS_PAGE: usize = 10;
const ID_SERVER_LOG: usize = 11;
const ID_SETUP: usize = 12;
const ID_GIVE_BACK: usize = 13;
const ID_DRIVER: usize = 14;
const ID_LOGS: usize = 15;
const ID_ABOUT: usize = 16;
const ID_LOCAL: usize = 20;
const ID_HOST: usize = 21;
const ID_JOIN: usize = 22;
const ID_COPY_CODE: usize = 23;
const ID_NEW_CODE: usize = 24;
const ID_FRIENDS_ON: usize = 30;
const ID_FRIENDS_RENAME: usize = 31;
const ID_FRIENDS_OFF: usize = 32;
const ID_FRIENDS_FORGET: usize = 33;
/// The join code box.
const ID_ENTRY: usize = 100;
const EM_SETSEL: u32 = 0x00B1;
const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETCUEBANNER: u32 = 0x1501;
const CF_UNICODETEXT: u32 = 13;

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
/// The join code box (also its GDI colour, as 0x00BBGGRR).
const FIELD: Rgb = (0.125, 0.125, 0.145);
const FIELD_GDI: u32 = 0x0025_2020;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    None,
    Action,
    Menu,
    /// Copy the join code.
    Copy,
    /// Close the join code box.
    Cancel,
    /// The Friends page, on and off.
    Friends,
    /// Switch friends on (asks for a name).
    TurnOn,
    /// Copy this PC's friend code.
    FriendCopy,
    AddFriend,
    /// About Raven Suite Pro.
    Pro,
    /// A row's button: the row, the button.
    Row(usize, usize),
    /// A friend's name (a menu to remove them).
    Name(usize),
    /// A banner's buttons.
    BannerYes(usize),
    BannerNo(usize),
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
    /// Small wrapped text in the bottom panel.
    note: IDWriteTextFormat,
    /// The join code.
    code: IDWriteTextFormat,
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
        note: format(ui, 13.0, normal, l, n, false)?,
        code: format(w!("Consolas"), 18.0, semi, l, m, false)?,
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
    rt: &'a ID2D1RenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    dw: &'a IDWriteFactory,
    f: &'a Fonts,
    scale: f32,
    cw: f32,
    ch: f32,
    /// The bottom of the space for cards (above the bottom panel).
    bottom: f32,
    /// The top of that space (under the bar and the banners).
    top: f32,
    hot: Hit,
    down: Hit,
    hits: Vec<(Hit, D2D_RECT_F)>,
    /// Where the join code box goes, while it is shown.
    field: Option<D2D_RECT_F>,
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
        self.button_at(Hit::Action, label, rc, true);
    }

    /// A blue button, or a quiet one (`primary` false).
    fn button_at(&mut self, id: Hit, label: &str, rc: D2D_RECT_F, primary: bool) {
        self.hits.push((id, rc));
        let (down, hot) = (self.down == id, self.hot == id);
        if primary {
            self.color(
                if down {
                    BLUE_DOWN
                } else if hot {
                    BLUE_HOT
                } else {
                    BLUE
                },
                1.0,
            );
        } else {
            self.color(WHITE, if down { 0.22 } else if hot { 0.16 } else { 0.09 });
        }
        self.round(rc, self.px(6.0));
        self.color(WHITE, 1.0);
        self.text(label, &self.f.button, rc);
    }

    fn column(&self) -> (f32, f32) {
        let w = (self.cw - self.px(32.0)).min(self.px(620.0)).max(self.px(120.0));
        ((self.cw - w) / 2.0, w)
    }

    fn bar(&mut self, st: &Status, waiting: usize, friends_open: bool) {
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
        let x = x - btn - self.px(4.0);
        if friends_open {
            self.color(WHITE, 0.12);
            self.round(rect(x, (bar_h - btn) / 2.0, x + btn, (bar_h + btn) / 2.0), self.px(6.0));
        }
        self.icon_button(Hit::Friends, GLYPH_FRIENDS, x, (bar_h - btn) / 2.0, btn);
        if waiting > 0 {
            self.color(BLUE_HOT, 1.0);
            self.dot(x + btn - self.px(7.0), (bar_h - btn) / 2.0 + self.px(7.0), self.px(4.5));
        }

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
        let mut y = self.top.max((self.bottom - (title_h + body_h + notice_h + action_h)) / 2.0);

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
        let said = view::chat(st);
        let (x, w) = self.column();
        let title_h = self.height(&title, &self.f.title, w) + self.px(14.0);
        let body_h = self.height(&body, &self.f.body, w) + self.px(6.0);
        let (row_h, pad, gap) = (self.px(28.0), self.px(12.0), self.px(20.0));
        let (left, right) = (x + pad + self.px(4.0), x + w - pad - self.px(4.0));

        // What is left for the two panels between the bar and the toasts.
        let room = self.bottom - self.top - self.px(46.0) - title_h - body_h;

        // The room's chat: its newest lines, in at most half of that while players are listed too.
        let (head_h, said_gap, said_name_w) = (self.px(26.0), self.px(5.0), self.px(104.0));
        let said_w = (right - left - said_name_w).max(self.px(60.0));
        let chat_room = if rows.is_empty() { room - gap } else { (room - 2.0 * gap) / 2.0 } - head_h - 2.0 * pad;
        let mut lines = Vec::new();
        let mut lines_h = 0.0;
        for l in said.iter().rev() {
            let h = self.height(&l.text, &self.f.note, said_w).max(self.px(18.0)) + said_gap;
            if lines_h + h > chat_room {
                break;
            }
            lines_h += h;
            lines.push((l, h));
        }
        lines.reverse();
        let chat_h = if lines.is_empty() { 0.0 } else { head_h + lines_h + 2.0 * pad };

        // As many rows as fit in the rest.
        let room = room - gap - 2.0 * pad - if chat_h > 0.0 { chat_h + gap } else { 0.0 };
        let fit = (room / row_h).floor().max(0.0) as usize;
        if rows.len() > fit {
            let more = rows.len() - fit.saturating_sub(1);
            rows.truncate(fit.saturating_sub(1));
            if fit > 0 {
                rows.push(Row::Note(format!("\u{2026} and {more} more")));
            }
        }
        let panel_h = if rows.is_empty() { 0.0 } else { rows.len() as f32 * row_h + 2.0 * pad };
        let total = title_h
            + body_h
            + if panel_h > 0.0 { gap + panel_h } else { 0.0 }
            + if chat_h > 0.0 { gap + chat_h } else { 0.0 };
        let mut y = self.top.max((self.bottom - self.px(40.0) - total) / 2.0);

        self.color(WHITE, 0.96);
        self.text(&title, &self.f.title, rect(x, y, x + w, y + title_h));
        y += title_h;
        self.color(WHITE, 0.72);
        self.text(&body, &self.f.body, rect(x, y, x + w, y + body_h));
        y += body_h;
        if panel_h > 0.0 {
            y += gap;
            self.color(WHITE, 0.05);
            self.round(rect(x, y, x + w, y + panel_h), self.px(8.0));
        }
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
        y += panel_h;
        if chat_h <= 0.0 {
            return;
        }

        y += gap;
        self.color(WHITE, 0.05);
        self.round(rect(x, y, x + w, y + chat_h), self.px(8.0));
        let hint_w = self.px(230.0).min((right - left) * 0.6);
        self.color(WHITE, 0.95);
        self.text("Chat", &self.f.row_bold, rect(left, y + pad, right - hint_w, y + pad + head_h - self.px(4.0)));
        self.color(WHITE, 0.42);
        self.text(
            "Written in the menu on the PSP (PS button)",
            &self.f.row_right,
            rect(right - hint_w, y + pad, right, y + pad + head_h - self.px(4.0)),
        );
        let mut ly = y + pad + head_h;
        for (l, h) in &lines {
            // (a name too long for its place is cut off, not wrapped)
            if l.own {
                self.color(BLUE_HOT, 1.0);
            } else {
                self.color(WHITE, 0.55);
            }
            self.text(&l.name, &self.f.note, rect(left, ly, left + said_name_w - self.px(10.0), ly + self.px(18.0)));
            self.color(WHITE, 0.9);
            self.text(&l.text, &self.f.note, rect(left + said_name_w, ly, right, ly + h));
            ly += h;
        }
    }

    /// Asks for a join code; the box itself is an edit control placed over [`Painter::field`].
    fn entry(&mut self, kind: EntryKind, error: Option<&str>, friends_on: bool) {
        let (x, w) = self.column();
        let (title, body, ok) = match kind {
            EntryKind::Join => ("Join a friend's game", "Paste the join code your friend sent you.", "Join"),
            EntryKind::Friend => (
                "Add a friend",
                "Type or paste your friend's friend code. They find it on the Friends page of their PSP-Connect.",
                "Add",
            ),
            EntryKind::Name => (
                "Your name for friends",
                "The name your friends see, next to the game your PSP plays. At most 24 characters.",
                if friends_on { "Save" } else { "Turn on" },
            ),
        };
        let title_h = self.height(title, &self.f.title, w) + self.px(14.0);
        let body_h = self.height(body, &self.f.body, w) + self.px(16.0);
        let field_h = self.px(46.0);
        let error_h = error.map(|e| self.height(e, &self.f.body, w) + self.px(12.0)).unwrap_or(0.0);
        let buttons_h = self.px(38.0);
        let total = title_h + body_h + field_h + error_h + self.px(20.0) + buttons_h;
        let mut y = self.top.max((self.bottom - total) / 2.0);
        self.color(WHITE, 0.96);
        self.text(title, &self.f.title, rect(x, y, x + w, y + title_h));
        y += title_h;
        self.color(WHITE, 0.72);
        self.text(body, &self.f.body, rect(x, y, x + w, y + body_h));
        y += body_h;
        let fw = w.min(self.px(520.0));
        let field = rect((self.cw - fw) / 2.0, y, (self.cw + fw) / 2.0, y + field_h);
        self.color(FIELD, 1.0);
        self.round(field, self.px(6.0));
        self.field = Some(field);
        y += field_h;
        if let Some(e) = error {
            self.color(AMBER, 0.95);
            self.text(e, &self.f.body, rect(x, y + self.px(10.0), x + w, y + error_h));
            y += error_h;
        }
        y += self.px(20.0);
        let (bw, gap) = (self.px(150.0), self.px(12.0));
        let left = self.cw / 2.0 - bw - gap / 2.0;
        self.button_at(Hit::Action, ok, rect(left, y, left + bw, y + buttons_h), true);
        let left = self.cw / 2.0 + gap / 2.0;
        self.button_at(Hit::Cancel, "Cancel", rect(left, y, left + bw, y + buttons_h), false);
    }

    /// The panel along the bottom (hosting or joining) or a quiet line; sets [`Painter::bottom`].
    fn footer(&mut self, footer: &Footer) {
        let margin = self.px(16.0);
        match footer {
            Footer::Hint(t) => {
                let h = self.px(24.0);
                let rc = rect(self.px(16.0), self.ch - margin - h, self.cw - self.px(16.0), self.ch - margin);
                self.color(WHITE, 0.42);
                self.text(t, &self.f.row_center, rc);
                self.bottom = rc.top - self.px(4.0);
            }
            Footer::Panel { title, right: side, code, lines, warning } => {
                let (x, w) = self.column();
                let pad = self.px(14.0);
                let inner = w - 2.0 * pad;
                let (title_h, line_h) = (self.px(24.0), self.px(22.0));
                let (bw, bh) = (self.px(84.0), self.px(32.0));
                // The code is long: it wraps between its groups of five.
                let code_text = code.as_ref().map(|c| {
                    let group_w = self.width("XXXXX-", &self.f.code).max(1.0);
                    let per_line = ((inner - bw - self.px(12.0)) / group_w).floor().max(1.0) as usize;
                    let groups: Vec<&str> = c.split('-').collect();
                    groups.chunks(per_line).map(|g| g.join("-")).collect::<Vec<_>>().join("-\n")
                });
                let code_h = code_text
                    .as_ref()
                    .map(|t| (t.lines().count() as f32 * self.px(24.0) + self.px(14.0)).max(self.px(46.0)))
                    .unwrap_or(0.0);
                let warning_h = warning.as_ref().map(|t| self.height(t, &self.f.note, inner) + self.px(8.0)).unwrap_or(0.0);
                let h = pad + title_h + code_h + lines.len() as f32 * line_h + warning_h + pad;
                let top = self.ch - margin - h;
                self.color(WHITE, 0.05);
                self.round(rect(x, top, x + w, top + h), self.px(8.0));
                let (left, right) = (x + pad, x + w - pad);
                let mut y = top + pad;
                let right_w = self.px(140.0);
                self.color(WHITE, 0.95);
                self.text(title, &self.f.row_bold, rect(left, y, right - right_w, y + title_h));
                self.color(WHITE, 0.55);
                self.text(side, &self.f.row_right, rect(right - right_w, y, right, y + title_h));
                y += title_h;
                if let Some(code) = &code_text {
                    let by = y + (code_h - bh) / 2.0;
                    self.color(WHITE, 0.98);
                    self.text(code, &self.f.code, rect(left, y, right - bw - self.px(10.0), y + code_h));
                    self.button_at(Hit::Copy, "Copy", rect(right - bw, by, right, by + bh), true);
                    y += code_h;
                }
                for l in lines {
                    self.color(WHITE, 0.72);
                    self.text(l, &self.f.row, rect(left, y, right, y + line_h));
                    y += line_h;
                }
                if let Some(t) = warning {
                    self.color(AMBER, 0.95);
                    self.text(t, &self.f.note, rect(left, y + self.px(6.0), right, y + warning_h));
                }
                self.bottom = top - self.px(8.0);
            }
        }
    }

    fn toast(&self, t: &str) {
        let h = self.px(34.0);
        let w = (self.width(t, &self.f.button) + self.px(36.0)).min(self.cw - self.px(24.0));
        let bottom = self.bottom - self.px(6.0);
        let rc = rect((self.cw - w) / 2.0, bottom - h, (self.cw + w) / 2.0, bottom);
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
    /// The join code box, while it is shown.
    entry: Option<Entry>,
    /// Where the window wants the join code box (client pixels), after painting.
    field: Option<RECT>,
    friends: Option<Friends>,
    fst: FStatus,
    /// The Friends page is shown.
    page: bool,
    /// The game and hosting last told to friends.
    presence: Option<(Option<String>, bool)>,
    /// Rows of the friends list scrolled past, how many rows there are and how many fit.
    scroll: usize,
    rows_total: usize,
    rows_fit: usize,
}

/// The join code box: an edit control on the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    /// A join code.
    Join,
    /// A friend code, to add a friend.
    Friend,
    /// The name friends see.
    Name,
}

struct Entry {
    kind: EntryKind,
    edit: HWND,
    font: HFONT,
    font_scale: f32,
    error: Option<String>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// The join code box's background, for WM_CTLCOLOREDIT (answered without the app).
    static FIELD_BRUSH: RefCell<Option<HBRUSH>> = const { RefCell::new(None) };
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
        let (Some(rt), Some(brush)) = (self.rt.clone(), self.brush.clone()) else { return };
        if self.draw(&rt, &brush).is_err() {
            self.discard_target();
        }
    }

    /// Draws the window into `rt` (its own, or a picture's).
    fn draw(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush) -> windows::core::Result<()> {
        if self.fonts.is_none() {
            self.fonts = make_fonts(&self.dw, self.scale).ok();
        }
        let Some(fonts) = self.fonts.as_ref() else { return Ok(()) };
        let mut p = Painter {
            rt,
            brush,
            dw: &self.dw,
            f: fonts,
            scale: self.scale,
            cw: self.cw,
            ch: self.ch,
            bottom: self.ch,
            top: 52.0 * self.scale,
            hot: self.hot,
            down: self.down,
            hits: Vec::new(),
            field: None,
        };
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: BACKGROUND.0, g: BACKGROUND.1, b: BACKGROUND.2, a: 1.0 }));
        }
        let mut footer = view::footer(&self.st);
        // On the Friends page the join code goes with each invite: a line, not the whole code.
        if self.page && self.entry.is_none() {
            if let Footer::Panel { code: code @ Some(_), lines, .. } = &mut footer {
                *code = None;
                *lines = vec!["Invite friends from the list, or copy the join code from the menu at the top right.".into()];
            }
        }
        p.footer(&footer);
        p.banners(&self.banners());
        if let Some(e) = &self.entry {
            p.entry(e.kind, e.error.as_deref(), self.fst.on);
        } else if self.page {
            let (total, fit) = p.friends_page(&self.friends_page(), self.scroll);
            self.rows_total = total;
            self.rows_fit = fit;
        } else {
            match view::card(&self.st) {
                Some(card) => p.card(&card, self.st.notice.as_deref()),
                None => p.connected(&self.st),
            }
        }
        if let Some((t, _)) = &self.toast {
            p.toast(t);
        }
        p.bar(&self.st, crate::friends_view::waiting(&self.fst), self.page);
        let hits = std::mem::take(&mut p.hits);
        let field = p.field;
        let drawn = unsafe { rt.EndDraw(None, None) };
        self.hits = hits;
        // The box's text sits in the middle of the drawn field.
        self.field = field.map(|f| {
            let inset = (f.bottom - f.top - self.px(24.0)).max(0.0) / 2.0;
            RECT {
                left: (f.left + self.px(10.0)) as i32,
                top: (f.top + inset) as i32,
                right: (f.right - self.px(10.0)) as i32,
                bottom: (f.bottom - inset) as i32,
            }
        });
        drawn
    }

    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    /// Draws the window as it is into a PNG file: for the README and for checking a screen's
    /// layout without a screen.
    fn shot(&mut self, path: &std::path::Path) -> windows::core::Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let (w, h) = (self.cw as u32, self.ch as u32);
            let bitmap = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = self.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
            let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None)?;
            self.draw(&rt, &brush)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
            let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(None)?;
            frame.SetSize(w, h)?;
            let mut format = GUID_WICPixelFormat32bppPBGRA;
            frame.SetPixelFormat(&mut format)?;
            frame.WriteSource(&bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()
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
        self.pull_friends();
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
        if self.entry.is_some() {
            return None;
        }
        view::card(&self.st).and_then(|c| c.action).map(|(_, a)| a)
    }

    fn toast_now(&mut self, t: &str) {
        self.toasts.push_back(t.to_string());
        self.toast = None;
        self.next_toast();
        self.redraw();
    }

    /// Shows the box for a join code, a friend code or a name, with what is on the clipboard
    /// if it is such a code (or the name friends see now).
    fn open_entry(&mut self, kind: EntryKind) {
        if self.entry.is_some() {
            return;
        }
        let pasted = match kind {
            EntryKind::Join => clipboard_text().filter(|t| JoinCode::parse(t).is_ok()),
            EntryKind::Friend => clipboard_text().and_then(|t| friends::clean_code(&t)),
            EntryKind::Name => Some(self.fst.name.clone()).filter(|n| !n.is_empty()),
        };
        let (limit, cue, upper) = match kind {
            EntryKind::Join => (120, "PSPC-...", true),
            EntryKind::Friend => (16, "XXXXX-XXXXX", true),
            EntryKind::Name => (friends::NAME_MAX, "Your name", false),
        };
        unsafe {
            let inst = GetModuleHandleW(PCWSTR::null()).map(|m| HINSTANCE(m.0)).ok();
            let mut bits = ES_AUTOHSCROLL | ES_CENTER;
            if upper {
                bits |= ES_UPPERCASE;
            }
            let style = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(bits as u32);
            let Ok(edit) = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                PCWSTR::null(),
                style,
                0,
                0,
                10,
                10,
                Some(self.hwnd),
                Some(HMENU(ID_ENTRY as *mut c_void)),
                inst,
                None,
            ) else {
                return;
            };
            SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(limit)), None);
            let cue: Vec<u16> = cue.encode_utf16().chain(Some(0)).collect();
            SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
            if let Some(t) = &pasted {
                let _ = SetWindowTextW(edit, &HSTRING::from(t.trim()));
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            self.entry = Some(Entry { kind, edit, font: HFONT::default(), font_scale: 0.0, error: None });
        }
        self.redraw();
    }

    fn close_entry(&mut self) {
        if let Some(e) = self.entry.take() {
            unsafe {
                let _ = DestroyWindow(e.edit);
                if !e.font.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(e.font.0));
                }
                let _ = SetFocus(Some(self.hwnd));
            }
        }
        self.redraw();
    }

    /// Places the join code box over its field, after painting.
    fn place_entry(&mut self) {
        let scale = self.scale;
        let (Some(e), Some(r)) = (self.entry.as_mut(), self.field) else { return };
        unsafe {
            if e.font_scale != scale {
                let font = CreateFontW(
                    -(19.0 * scale) as i32,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Consolas"),
                );
                SendMessageW(e.edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
                if !e.font.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(e.font.0));
                }
                e.font = font;
                e.font_scale = scale;
            }
            let _ = MoveWindow(e.edit, r.left, r.top, r.right - r.left, r.bottom - r.top, true);
            if !IsWindowVisible(e.edit).as_bool() {
                let _ = ShowWindow(e.edit, SW_SHOW);
                let _ = SetFocus(Some(e.edit));
            }
        }
    }

    /// Joins with the code in the box, or says what is wrong with it.
    fn submit_entry(&mut self) {
        let own = match &self.st.net {
            NetStatus::Hosting(h) => h.code.clone(),
            _ => None,
        };
        let Some(e) = self.entry.as_mut() else { return };
        let mut buf = [0u16; 256];
        let n = unsafe { GetWindowTextW(e.edit, &mut buf) }.max(0) as usize;
        let text = String::from_utf16_lossy(&buf[..n]);
        match e.kind {
            EntryKind::Join => {}
            EntryKind::Friend => {
                match friends::clean_code(&text) {
                    None => e.error = Some("That is not a friend code. A friend code has ten letters and digits, such as K7Q2M-9XDAB.".into()),
                    Some(code) if Some(&code) == self.fst.code.as_ref() => {
                        e.error = Some("That is your own friend code: send it to your friend.".into())
                    }
                    Some(code) => {
                        self.close_entry();
                        self.friends_do(Do::Add(code));
                        return;
                    }
                }
                self.redraw();
                return;
            }
            EntryKind::Name => {
                let name = friends::clean_name(&text);
                if name.is_empty() {
                    e.error = Some("Choose the name your friends will see.".into());
                    self.redraw();
                    return;
                }
                let on = self.fst.on;
                self.close_entry();
                self.friends_do(if on { Do::Rename(name) } else { Do::TurnOn { name } });
                self.page = true;
                return;
            }
        }
        match JoinCode::parse(&text) {
            Err(err) => e.error = Some(format!("{err:#}")),
            Ok(code) if own.as_deref() == Some(code.to_text().as_str()) => {
                e.error = Some("This is your own join code: send it to your friend.".into())
            }
            Ok(code) => {
                let code = code.to_text();
                self.close_entry();
                self.send(Command::SetMode(Mode::Join(code)));
                return;
            }
        }
        self.redraw();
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
            Action::Retry => Command::Retry,
            Action::EnterCode => return,
        });
    }
}

/// The clipboard's text, if it has some.
fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while n < 4096 && *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(mem);
            Some(s)
        })();
        let _ = CloseClipboard();
        text
    }
}

fn copy_text(hwnd: HWND, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
            let _ = GlobalUnlock(mem);
            // The clipboard owns the memory from here.
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).ok()?;
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// Copies the join code, with a toast.
fn copy_code(hwnd: HWND) {
    let code = with_app(|a| match &a.st.net {
        NetStatus::Hosting(h) => h.code.clone(),
        _ => None,
    });
    let Some(Some(code)) = code else { return };
    let ok = copy_text(hwnd, &code);
    with_app(|a| a.toast_now(if ok { "Join code copied" } else { "Could not copy the join code" }));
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

fn message(hwnd: Option<HWND>, text: &str, caption: &str, style: MESSAGEBOX_STYLE) -> bool {
    ask(hwnd, text, caption, style) == IDYES
}

fn ask(hwnd: Option<HWND>, text: &str, caption: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(hwnd, &HSTRING::from(text), &HSTRING::from(caption), style) }
}

/// Host a game: asks whether the router may be asked to open the port.
/// Flashes the window's taskbar button until it comes to the front (unless it is in front).
fn flash(hwnd: HWND) {
    unsafe {
        if GetForegroundWindow() == hwnd {
            return;
        }
        let info = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        let _ = FlashWindowEx(&info);
    }
}

/// Before joining another game: asks if friends who joined this PC's game would be dropped.
fn leaving_friends_ok(hwnd: HWND) -> bool {
    let friends = with_app(|a| match &a.st.net {
        NetStatus::Hosting(h) => h.friends.len(),
        _ => 0,
    })
    .unwrap_or(0);
    friends == 0
        || message(
            Some(hwnd),
            "Friends are in your game: they are disconnected if you join another one.\n\nJoin anyway?",
            "PSP-Connect",
            MB_YESNO | MB_ICONQUESTION,
        )
}

fn start_hosting(hwnd: HWND) {
    let text = format!(
        "Friends join your game over the internet with a join code that PSP-Connect shows here.\n\n\
         For that, your router has to let them in on UDP port {HOST_PORT}. PSP-Connect can ask the router \
         to open it (UPnP); it closes it again when you stop hosting.\n\n\
         Ask the router to open the port?\n\n\
         (Choose No if you have forwarded the port yourself, or do not want the router changed.)"
    );
    let r = ask(Some(hwnd), &text, "Host a game", MB_YESNOCANCEL | MB_ICONQUESTION);
    if r == IDYES || r == IDNO {
        with_app(|a| a.send(Command::SetMode(Mode::Host { upnp: r == IDYES })));
    }
}

/// Play on this PC only, after asking if friends would be dropped.
fn play_here(hwnd: HWND, st: &Status) {
    let friends = match &st.net {
        NetStatus::Hosting(h) => h.friends.len(),
        _ => 0,
    };
    if friends > 0
        && !message(
            Some(hwnd),
            "Friends are in your game: they are disconnected if you stop hosting.\n\nStop hosting?",
            "PSP-Connect",
            MB_YESNO | MB_ICONQUESTION,
        )
    {
        return;
    }
    with_app(|a| a.send(Command::SetMode(Mode::Local)));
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
    let Some((st, fst)) = with_app(|a| (a.st.clone(), a.fst.clone())) else { return };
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
        let check = |id: usize, label: &str, on: bool| {
            let flags = if on { MF_STRING | MF_CHECKED } else { MF_STRING };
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
        check(ID_LOCAL, "Play on this PC only", st.mode == Mode::Local);
        check(ID_HOST, "Host a game for friends\u{2026}", matches!(st.mode, Mode::Host { .. }));
        check(ID_JOIN, "Join a friend's game\u{2026}", matches!(st.mode, Mode::Join(_)));
        if let NetStatus::Hosting(h) = &st.net {
            add(ID_COPY_CODE, "Copy the join code", h.code.is_some());
            add(ID_NEW_CODE, "Make a new join code\u{2026}", true);
            for l in &h.reach {
                add(0, l, false);
            }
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
        if fst.on {
            add(ID_FRIENDS_RENAME, "Change your name for friends\u{2026}", true);
            add(ID_FRIENDS_OFF, "Turn friends off", true);
            add(ID_FRIENDS_FORGET, "Remove your friend code\u{2026}", true);
        } else {
            add(ID_FRIENDS_ON, "Turn on friends\u{2026}", true);
        }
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
        ID_LOCAL if st.mode != Mode::Local => play_here(hwnd, &st),
        ID_HOST if !matches!(st.mode, Mode::Host { .. }) => start_hosting(hwnd),
        ID_JOIN => {
            with_app(|a| a.open_entry(EntryKind::Join));
        }
        ID_COPY_CODE => copy_code(hwnd),
        ID_FRIENDS_ON | ID_FRIENDS_RENAME => {
            with_app(|a| {
                a.page = true;
                a.open_entry(EntryKind::Name);
            });
        }
        ID_FRIENDS_OFF => {
            with_app(|a| a.friends_do(Do::TurnOff));
        }
        ID_FRIENDS_FORGET => {
            if message(
                Some(hwnd),
                "Remove your friend code? Raven Suite's friends service forgets this PC: your friends, your friend \
                 requests and your invites go, and your friends no longer see you.\n\n\
                 Switching friends on again gives this PC a new friend code.",
                "Friends",
                MB_YESNO | MB_ICONQUESTION,
            ) {
                with_app(|a| a.friends_do(Do::Forget));
            }
        }
        ID_NEW_CODE => {
            if message(
                Some(hwnd),
                "Make a new join code? The current code stops working, and friends who joined with it are \
                 disconnected (they can join again with the new code).",
                "PSP-Connect",
                MB_YESNO | MB_ICONQUESTION,
            ) {
                with_app(|a| a.send(Command::NewCode));
            }
        }
        _ => {}
    }
}

fn clicked(hwnd: HWND, id: Hit) {
    match id {
        Hit::Action => {
            with_app(|a| {
                if a.entry.is_some() {
                    a.submit_entry();
                } else if a.action() == Some(Action::EnterCode) {
                    a.open_entry(EntryKind::Join);
                } else if let Some(action) = a.action() {
                    a.run(action);
                }
            });
        }
        Hit::Friends => {
            with_app(|a| {
                a.close_entry();
                a.page = !a.page;
                a.scroll = 0;
                a.redraw();
            });
        }
        Hit::TurnOn
        | Hit::FriendCopy
        | Hit::AddFriend
        | Hit::Pro
        | Hit::Row(..)
        | Hit::Name(_)
        | Hit::BannerYes(_)
        | Hit::BannerNo(_) => friends_paint::clicked(hwnd, id),
        Hit::Copy => copy_code(hwnd),
        Hit::Cancel => {
            with_app(App::close_entry);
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
            with_app(App::place_entry);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wp.0 as *mut c_void);
            let _ = SetTextColor(hdc, COLORREF(0x00FF_FFFF));
            let _ = SetBkColor(hdc, COLORREF(FIELD_GDI));
            let brush = FIELD_BRUSH.with(|b| *b.borrow_mut().get_or_insert_with(|| CreateSolidBrush(COLORREF(FIELD_GDI))));
            LRESULT(brush.0 as isize)
        }
        WM_APP_ENTRY_KEY => {
            if wp.0 == VK_ESCAPE.0 as usize {
                with_app(App::close_entry);
            } else {
                with_app(App::submit_entry);
            }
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
            mm.ptMinTrackSize = POINT { x: (480.0 * s) as i32, y: (440.0 * s) as i32 };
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
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            with_app(|a| {
                if a.page && a.entry.is_none() {
                    let steps = -delta / 120 * 2;
                    let max = a.rows_total.saturating_sub(a.rows_fit.max(1)) as i32;
                    let scroll = (a.scroll as i32 + steps).clamp(0, max.max(0)) as usize;
                    if scroll != a.scroll {
                        a.scroll = scroll;
                        a.redraw();
                    }
                }
            });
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
                    if a.page || a.entry.is_some() {
                        // (Enter belongs to the page's own buttons there)
                    } else if a.action() == Some(Action::EnterCode) {
                        a.open_entry(EntryKind::Join);
                    } else if let Some(action) = a.action() {
                        a.run(action);
                    }
                });
            } else if wp.0 == VK_ESCAPE.0 as usize {
                with_app(App::close_entry);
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
    /// The mode: from the command line, else as chosen last time.
    Engine(Option<Mode>),
    /// A demo screen, and the picture file to draw it into instead of showing it.
    Demo(Demo, Option<std::path::PathBuf>),
}

const USAGE: &str = "Usage: PSP-Connect.exe [--server HOST] [--demo SCREEN [--shot FILE.png]]";

fn parse_args(args: &[String]) -> Result<Start, String> {
    let mut start = Start::Engine(None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--server" => match it.next() {
                Some(h) if !h.is_empty() => start = Start::Engine(Some(Mode::Remote(h.clone()))),
                _ => return Err(format!("--server needs a host name or address.\n\n{USAGE}")),
            },
            "--demo" => match it.next().and_then(|s| crate::demo::status(s)) {
                Some(demo) => start = Start::Demo(demo, None),
                None => return Err(format!("--demo needs one of: {}.\n\n{USAGE}", crate::demo::SCREENS)),
            },
            "--shot" => match (&mut start, it.next()) {
                (Start::Demo(_, shot), Some(path)) if !path.is_empty() => *shot = Some(path.into()),
                _ => return Err(format!("--shot needs --demo SCREEN before it, and a file name.\n\n{USAGE}")),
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
    if let Start::Demo(_, Some(path)) = &start {
        let path = path.clone();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        if let Err(e) = run(start) {
            eprintln!("PSP-Connect could not draw {}: {e}", path.display());
            std::process::exit(1);
        }
        return;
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
        // Clip children: the join code box is an edit control on the window.
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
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
        let mut rc = RECT { left: 0, top: 0, right: (760.0 * scale) as i32, bottom: (560.0 * scale) as i32 };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE::default(), dpi);
        let _ = SetWindowPos(hwnd, None, 0, 0, rc.right - rc.left, rc.bottom - rc.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        // A dark title bar, where Windows supports it (DWMWA_USE_IMMERSIVE_DARK_MODE).
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const i32 as *const c_void, 4);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);

        let raw = hwnd.0 as isize;
        let mut entry = None;
        let mut shot = None;
        let mut page = false;
        let notify = move || {
            let _ = PostMessageW(Some(HWND(raw as *mut c_void)), WM_APP_STATUS, WPARAM(0), LPARAM(0));
        };
        let (engine, st, toast, friends, fst) = match start {
            Start::Engine(mode) => {
                let engine = Engine::start(mode.or_else(net::load_mode).unwrap_or(Mode::Local), Box::new(notify));
                let st = engine.poll();
                let friends = Friends::start(
                    data_dir(),
                    Box::new(friends::Http::new(&friends::service_url())),
                    Box::new(notify),
                );
                let fst = friends.poll();
                (Some(engine), st, None, Some(friends), fst)
            }
            // A demo's toast stays up.
            Start::Demo(demo, file) => {
                entry = demo.entry;
                page = demo.friends_page;
                shot = file;
                let toast = demo.toast.map(|t| (t.to_string(), Instant::now() + Duration::from_secs(3600)));
                (None, demo.status, toast, None, demo.friends)
            }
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
                entry: None,
                field: None,
                friends,
                fst,
                page,
                presence: None,
                scroll: 0,
                rows_total: 0,
                rows_fit: 0,
            })
        });
        if let Some(kind) = entry {
            with_app(|a| a.open_entry(kind));
        }
        if let Some(path) = shot {
            let drawn = with_app(|a| a.shot(&path)).unwrap_or(Ok(()));
            let _ = DestroyWindow(hwnd);
            APP.with(|cell| cell.borrow_mut().take());
            return drawn;
        }
        SetTimer(Some(hwnd), TIMER, 250, None);
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // Enter and Esc in the join code box go to the window.
            if msg.message == WM_KEYDOWN
                && (msg.wParam.0 == VK_RETURN.0 as usize || msg.wParam.0 == VK_ESCAPE.0 as usize)
                && msg.hwnd != hwnd
                && GetParent(msg.hwnd).is_ok_and(|p| p == hwnd)
            {
                let _ = PostMessageW(Some(hwnd), WM_APP_ENTRY_KEY, msg.wParam, LPARAM(0));
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let app = APP.with(|cell| cell.borrow_mut().take());
        if let Some(mut app) = app {
            if let Some(engine) = app.engine.take() {
                engine.stop();
            }
            if let Some(friends) = app.friends.take() {
                friends.stop();
            }
        }
    }
    Ok(())
}
