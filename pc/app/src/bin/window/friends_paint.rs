//! The window's Friends page and invite banners: drawing them, and what their buttons do.
//! (A part of ui.rs, in a file of its own.)

use pspconnect::engine::Command;
use pspconnect::friends::Do;
use pspconnect::net::Mode;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, SetForegroundWindow, TrackPopupMenu, MB_DEFBUTTON2, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_ICONWARNING, MB_YESNO, MF_GRAYED, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};
use windows::core::HSTRING;

use super::{copy_text, message, open, rect, with_app, App, EntryKind, Hit, Painter, AMBER, BLUE, GREEN, GREY, WHITE};
use pspconnect::friends_view::{self, Act, Banner, Page, Row};

/// Raven Suite's Pro page.
pub const PRO_PAGE: &str = "https://raven-suite.com/#pro";

const BANNER_TINT: (f32, f32, f32) = (0.22, 0.50, 0.96);

impl Painter<'_> {
    /// The invites and asks along the top, under the bar; moves [`Painter::top`] below them.
    pub(super) fn banners(&mut self, banners: &[Banner]) {
        let (x, w) = self.column();
        let (h, gap, pad) = (self.px(48.0), self.px(8.0), self.px(12.0));
        let (bw, bh) = (self.px(92.0), self.px(30.0));
        for (i, b) in banners.iter().take(2).enumerate() {
            let top = self.top;
            let rc = rect(x, top, x + w, top + h);
            self.color(BANNER_TINT, 0.22);
            self.round(rc, self.px(8.0));
            let (yes, no) = match b {
                Banner::Invite { .. } => ("Join", "Not now"),
                Banner::Ask { can_invite: true, .. } => ("Invite", "Not now"),
                Banner::Ask { can_invite: false, .. } => ("Copy code", "Not now"),
            };
            let by = top + (h - bh) / 2.0;
            let no_rc = rect(x + w - pad - bw, by, x + w - pad, by + bh);
            let yes_rc = rect(no_rc.left - self.px(8.0) - bw, by, no_rc.left - self.px(8.0), by + bh);
            let text = match b {
                Banner::Invite { text, .. } | Banner::Ask { text, .. } => text.as_str(),
            };
            let more = if i == 1 && banners.len() > 2 { format!("   (and {} more)", banners.len() - 2) } else { String::new() };
            self.color(WHITE, 0.96);
            self.text(&format!("{text}{more}"), &self.f.row_bold, rect(x + pad, top, yes_rc.left - self.px(10.0), top + h));
            self.small_button(Hit::BannerYes(i), yes, yes_rc, true);
            self.small_button(Hit::BannerNo(i), no, no_rc, false);
            self.top = top + h + gap;
        }
    }

    /// A button with the rows' font: blue (`primary`) or quiet.
    pub(super) fn small_button(&mut self, id: Hit, label: &str, rc: D2D_RECT_F, primary: bool) {
        self.hits.push((id, rc));
        let (down, hot) = (self.down == id, self.hot == id);
        if primary {
            self.color(BLUE, if down { 0.8 } else if hot { 1.0 } else { 0.92 });
        } else {
            self.color(WHITE, if down { 0.22 } else if hot { 0.16 } else { 0.09 });
        }
        self.round(rc, self.px(6.0));
        self.color(WHITE, 1.0);
        self.text(label, &self.f.row_center, rc);
    }

    /// The Friends page. `scroll` rows of the list are skipped; says how many rows there are
    /// and how many fit, for the mouse wheel.
    pub(super) fn friends_page(&mut self, page: &Page, scroll: usize) -> (usize, usize) {
        let (x, w) = self.column();
        match page {
            Page::Off { title, body, button } => {
                let title_h = self.height(title, &self.f.title, w) + self.px(14.0);
                let body_h = self.height(body, &self.f.body, w) + self.px(6.0);
                let total = title_h + body_h + self.px(58.0);
                let mut y = self.top.max((self.bottom - total) / 2.0);
                self.color(WHITE, 0.96);
                self.text(title, &self.f.title, rect(x, y, x + w, y + title_h));
                y += title_h;
                self.color(WHITE, 0.72);
                self.text(body, &self.f.body, rect(x, y, x + w, y + body_h));
                y += body_h;
                let (bw, bh) = (self.px(190.0), self.px(38.0));
                let rc = rect((self.cw - bw) / 2.0, y + self.px(14.0), (self.cw + bw) / 2.0, y + self.px(14.0) + bh);
                self.button_at(Hit::TurnOn, button, rc, true);
                (0, 0)
            }
            Page::On { code, name, add_locked, hint, problem, rows, pro_note } => {
                let mut y = self.top + self.px(4.0);
                let line_h = self.px(22.0);
                // The friend code, with Copy, and Add a friend at the right.
                self.color(WHITE, 0.55);
                self.text("Your friend code", &self.f.row, rect(x, y, x + w, y + line_h));
                y += line_h;
                let (bh, code_h) = (self.px(32.0), self.px(38.0));
                let by = y + (code_h - bh) / 2.0;
                // The code is long (it is the key itself): its start, and Copy for all of it.
                let shown = pspconnect::friends::short_code(code);
                let code_w = self.width(&shown, &self.f.code) + self.px(14.0);
                self.color(WHITE, 0.98);
                self.text(&shown, &self.f.code, rect(x, y, x + code_w, y + code_h));
                self.small_button(Hit::FriendCopy, "Copy", rect(x + code_w, by, x + code_w + self.px(72.0), by + bh), false);
                let add_w = self.px(if *add_locked { 168.0 } else { 132.0 });
                let add_label = if *add_locked { "Add a friend  \u{00B7}  Pro" } else { "Add a friend" };
                self.small_button(Hit::AddFriend, add_label, rect(x + w - add_w, by, x + w, by + bh), !*add_locked);
                y += code_h + self.px(2.0);
                self.color(WHITE, 0.55);
                self.text(&format!("Friends see you as {name}"), &self.f.row, rect(x, y, x + w, y + line_h));
                y += line_h;
                if let Some(h) = hint {
                    let hh = self.height(h, &self.f.note, w);
                    self.color(WHITE, 0.55);
                    self.text(h, &self.f.note, rect(x, y, x + w, y + hh));
                    y += hh;
                }
                if let Some(p) = problem {
                    let ph = self.height(p, &self.f.note, w) + self.px(6.0);
                    self.color(AMBER, 0.95);
                    self.text(p, &self.f.note, rect(x, y + self.px(4.0), x + w, y + ph));
                    y += ph;
                }
                y += self.px(12.0);

                // The note about Pro, at the foot.
                let note_h = pro_note.as_ref().map(|n| self.height(n, &self.f.note, w - self.px(112.0)).max(self.px(30.0)) + self.px(12.0)).unwrap_or(0.0);
                let list_bottom = self.bottom - self.px(8.0) - note_h;

                // The list: as many rows as fit, from `scroll`.
                let (pad, row_h, section_h) = (self.px(10.0), self.px(44.0), self.px(30.0));
                let height_of = |r: &Row| if matches!(r, Row::Section(_)) { section_h } else { row_h };
                let room = (list_bottom - y - 2.0 * pad).max(0.0);
                let scroll = scroll.min(rows.len().saturating_sub(1));
                let mut fit = 0;
                let mut used = 0.0;
                for r in &rows[scroll..] {
                    if used + height_of(r) > room {
                        break;
                    }
                    used += height_of(r);
                    fit += 1;
                }
                if fit > 0 {
                    self.color(WHITE, 0.05);
                    self.round(rect(x, y, x + w, y + used + 2.0 * pad), self.px(8.0));
                }
                let (left, right) = (x + pad + self.px(4.0), x + w - pad - self.px(4.0));
                let mut ry = y + pad;
                for (i, r) in rows.iter().enumerate().skip(scroll).take(fit) {
                    match r {
                        Row::Section(t) => {
                            self.color(WHITE, 0.5);
                            self.text(t, &self.f.row, rect(left, ry + self.px(4.0), right, ry + section_h));
                            ry += section_h;
                        }
                        Row::Note(t) => {
                            self.color(WHITE, 0.55);
                            self.text(t, &self.f.row_center, rect(left, ry, right, ry + row_h));
                            ry += row_h;
                        }
                        Row::Person { name, online, detail, buttons, friend, .. } => {
                            let mut nx = left;
                            if let Some(on) = online {
                                self.color(if *on { GREEN } else { GREY }, if *on { 1.0 } else { 0.6 });
                                self.dot(left + self.px(5.0), ry + row_h / 2.0, self.px(4.5));
                                nx += self.px(18.0);
                            }
                            let (bw, bh, bgap) = (self.px(104.0), self.px(30.0), self.px(8.0));
                            let buttons_w = buttons.len() as f32 * (bw + bgap);
                            let text_right = (right - buttons_w).max(nx);
                            let name_w = self.px(170.0).min((text_right - nx) * 0.45);
                            let name_rc = rect(nx, ry, nx + name_w, ry + row_h);
                            if *friend {
                                self.hits.push((Hit::Name(i), name_rc));
                                if self.hot == Hit::Name(i) {
                                    self.color(WHITE, 0.06);
                                    self.round(rect(nx - self.px(6.0), ry + self.px(6.0), nx + name_w, ry + row_h - self.px(6.0)), self.px(5.0));
                                }
                            }
                            self.color(WHITE, if online == &Some(false) { 0.7 } else { 0.95 });
                            self.text(name, &self.f.row_bold, name_rc);
                            self.color(WHITE, 0.55);
                            self.text(detail, &self.f.row, rect(nx + name_w + self.px(8.0), ry, text_right - self.px(6.0), ry + row_h));
                            let by = ry + (row_h - bh) / 2.0;
                            let mut bx = right - buttons_w + bgap;
                            for (j, b) in buttons.iter().enumerate() {
                                let label = if b.locked { format!("{}  \u{00B7}  Pro", b.label) } else { b.label.to_string() };
                                self.small_button(Hit::Row(i, j), &label, rect(bx, by, bx + bw, by + bh), b.primary && !b.locked);
                                bx += bw + bgap;
                            }
                            ry += row_h;
                        }
                    }
                }
                if scroll + fit < rows.len() || scroll > 0 {
                    self.color(WHITE, 0.4);
                    let t = format!("{}\u{2013}{} of {}   (scroll for more)", scroll + 1, scroll + fit, rows.len());
                    self.text(&t, &self.f.row_right, rect(x, y + used + 2.0 * pad + self.px(2.0), x + w, y + used + 2.0 * pad + self.px(22.0)));
                }

                if let Some(n) = pro_note {
                    let top = self.bottom - self.px(4.0) - note_h + self.px(8.0);
                    let bw = self.px(100.0);
                    self.color(WHITE, 0.5);
                    self.text(n, &self.f.note, rect(x, top, x + w - bw - self.px(12.0), top + note_h));
                    let by = top + (note_h - self.px(12.0) - self.px(30.0)) / 2.0;
                    self.small_button(Hit::Pro, "About Pro", rect(x + w - bw, by, x + w, by + self.px(30.0)), false);
                }
                (rows.len(), fit)
            }
        }
    }
}

/// The Pro page on the website, after saying what Pro is.
pub fn about_pro(hwnd: HWND) {
    let text = format!(
        "{}\n\n{} Open Raven Suite's Pro page?",
        friends_view::PRO_NOTE,
        pspconnect::edition::HOW
    );
    if message(Some(hwnd), &text, "Raven Suite Pro", MB_YESNO | MB_ICONINFORMATION) {
        open(hwnd, PRO_PAGE);
    }
}

/// A row's button, a banner's, or a friend's name was clicked.
pub fn clicked(hwnd: HWND, id: Hit) {
    let Some((page, banners)) = with_app(|a| (a.friends_page(), a.banners())) else { return };
    match id {
        Hit::TurnOn => {
            with_app(|a| a.open_entry(EntryKind::Name));
        }
        Hit::FriendCopy => {
            if let Page::On { code, .. } = &page {
                if copy_text(hwnd, code) {
                    with_app(|a| a.toast_now("Friend code copied"));
                }
            }
        }
        Hit::AddFriend => match &page {
            Page::On { add_locked: true, .. } => about_pro(hwnd),
            Page::On { .. } => {
                with_app(|a| a.open_entry(EntryKind::Friend));
            }
            _ => {}
        },
        Hit::Pro => about_pro(hwnd),
        Hit::Row(i, j) => {
            let Page::On { rows, .. } = &page else { return };
            let Some(Row::Person { code, name, buttons, .. }) = rows.get(i) else { return };
            let Some(b) = buttons.get(j) else { return };
            if b.locked {
                return about_pro(hwnd);
            }
            // What the button says first, such as what listing a room shows to whom; "No" is the default.
            if b.ask.as_ref().is_some_and(|q| !message(Some(hwnd), q, "PSP-Connect", MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2)) {
                return;
            }
            let code = code.clone();
            match b.act {
                Act::Invite => {
                    with_app(|a| {
                        if let Some(join) = friends_view::join_code(&a.st) {
                            a.friends_do(Do::Invite { code, join });
                        }
                    });
                }
                Act::Ask => {
                    with_app(|a| a.friends_do(Do::Ask(code)));
                }
                Act::Cancel => {
                    if message(Some(hwnd), &format!("Take {name} off your list? They can still add you."), "Friends", MB_YESNO | MB_ICONQUESTION) {
                        with_app(|a| a.friends_do(Do::Remove(code)));
                    }
                }
                Act::List => {
                    with_app(|a| a.friends_do(Do::ListRoom(true)));
                }
                Act::Unlist => {
                    with_app(|a| a.friends_do(Do::ListRoom(false)));
                }
                Act::Lock => {
                    with_app(|a| a.friends_do(Do::LockRoom(true)));
                }
                Act::Unlock => {
                    with_app(|a| a.friends_do(Do::LockRoom(false)));
                }
                Act::Remove => {
                    with_app(|a| a.friends_do(Do::RemovePlayer(code)));
                }
                Act::Join => {
                    if super::leaving_friends_ok(hwnd) {
                        with_app(|a| {
                            a.send(Command::SetMode(Mode::Join(code)));
                            a.page = false;
                            a.redraw();
                        });
                    }
                }
            }
        }
        Hit::Name(i) => {
            let Page::On { rows, .. } = &page else { return };
            let Some(Row::Person { code, name, .. }) = rows.get(i) else { return };
            let Some(Some(r)) = with_app(|a| a.hit_rect(Hit::Name(i))) else { return };
            let mut p = POINT { x: r.left as i32, y: r.bottom as i32 };
            let chosen = unsafe {
                let _ = ClientToScreen(hwnd, &mut p);
                let Ok(menu) = CreatePopupMenu() else { return };
                let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(pspconnect::friends::short_code(code)));
                let _ = AppendMenuW(menu, MF_STRING, 1, &HSTRING::from(format!("Remove {name} from friends\u{2026}")));
                let _ = SetForegroundWindow(hwnd);
                let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0;
                let _ = DestroyMenu(menu);
                id
            };
            if chosen == 1
                && message(
                    Some(hwnd),
                    &format!("Remove {name} from your friends? They stop seeing you online and can no longer be invited. To be friends again, you both add each other again."),
                    "Friends",
                    MB_YESNO | MB_ICONQUESTION,
                )
            {
                let code = code.clone();
                with_app(|a| a.friends_do(Do::Remove(code)));
            }
        }
        Hit::BannerYes(i) => match banners.get(i) {
            Some(Banner::Invite { id, join, .. }) => {
                let (id, join) = (id.clone(), join.clone());
                if super::leaving_friends_ok(hwnd) {
                    with_app(|a| {
                        a.friends_do(Do::DismissInvite(id));
                        a.send(Command::SetMode(Mode::Join(join)));
                        a.page = false;
                        a.redraw();
                    });
                }
            }
            Some(Banner::Ask { from, can_invite: true, .. }) => {
                let from = from.clone();
                with_app(|a| {
                    if let Some(join) = friends_view::join_code(&a.st) {
                        a.friends_do(Do::Invite { code: from, join });
                    }
                });
            }
            Some(Banner::Ask { from, can_invite: false, .. }) => {
                let from = from.clone();
                super::copy_code(hwnd);
                with_app(|a| a.friends_do(Do::DismissAsk(from)));
            }
            None => {}
        },
        Hit::BannerNo(i) => match banners.get(i) {
            Some(Banner::Invite { id, .. }) => {
                let id = id.clone();
                with_app(|a| a.friends_do(Do::DismissInvite(id)));
            }
            Some(Banner::Ask { from, .. }) => {
                let from = from.clone();
                with_app(|a| a.friends_do(Do::DismissAsk(from)));
            }
            None => {}
        },
        _ => {}
    }
}

impl App {
    pub(super) fn friends_page(&self) -> Page {
        friends_view::page(&self.fst, &self.st, pspconnect::system::now())
    }

    pub(super) fn banners(&self) -> Vec<Banner> {
        friends_view::banners(&self.fst, &self.st)
    }

    pub(super) fn friends_do(&mut self, d: Do) {
        match &self.friends {
            Some(f) => f.send(d),
            // A demo: only show that it was asked.
            None => self.toast_now("(demo) done"),
        }
    }

    /// Takes the friends thread's news, and tells it what the PSP plays and whether this PC hosts.
    pub(super) fn pull_friends(&mut self) {
        let Some(f) = &self.friends else { return };
        let mut fs = f.poll();
        friends_view::tell(f, &self.st, &mut self.presence);
        self.toasts.extend(fs.toasts.drain(..));
        if fs.news > 0 {
            super::flash(self.hwnd);
        }
        self.fst = fs;
        if !self.fst.on && self.page && self.fst.code.is_none() {
            self.scroll = 0;
        }
    }
}
