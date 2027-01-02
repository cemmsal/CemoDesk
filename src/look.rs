//! Renkler, yazi tipi ve ortak arayuz parcalari.
use eframe::egui::*;
use std::sync::{Arc, atomic::{AtomicBool, Ordering::SeqCst}};

/// Acik tema etkin mi? Her karede `follow` ile guncellenir.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// Renk rolleri: (koyu, acik). Kart ustundeki yazilar iki temada da en az 4,5:1 karsitlik verir.
macro_rules! roles {
    ($($n:ident $d:expr, $l:expr;)*) => { $(
        #[allow(non_snake_case)]
        pub fn $n() -> Color32 {
            let (r, g, b) = if LIGHT.load(SeqCst) { $l } else { $d };
            Color32::from_rgb(r, g, b)
        }
    )* };
}
roles! {
    BG (16, 20, 28), (243, 246, 250);
    CARD (26, 32, 44), (255, 255, 255);
    FIELD (17, 22, 32), (247, 249, 252);
    LINE (51, 62, 82), (213, 221, 232);
    TEXT (241, 245, 249), (23, 32, 51);
    DIM (167, 180, 201), (82, 96, 118);
    ACCENT (37, 99, 235), (29, 88, 209);
    ICON (147, 197, 253), (29, 78, 180);
    SOFT (42, 52, 71), (233, 238, 246);
    SOFT_HOVER (55, 68, 91), (218, 227, 240);
    SWITCH_OFF (84, 98, 124), (150, 163, 183);
    OK (74, 222, 154), (17, 116, 69);
    WARN (251, 191, 80), (146, 83, 5);
    BAD (255, 133, 139), (185, 28, 41);
    DANGER (201, 45, 59), (194, 35, 49);
    GREEN (21, 128, 76), (16, 119, 69);
    WARN_BOX (54, 43, 24), (255, 247, 225);
}

/// Dugme turleri. Dolu kirmizi: kendi ekranini ya da baglantiyi kesmek. Cerceveli kirmizi: ayrilmak, reddetmek.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Main, Soft, Outline, Danger, Good }

fn styled<R>(ui: &mut Ui, kind: Kind, add: impl FnOnce(&mut Ui) -> R) -> R {
    let dark = |c: Color32, k: f32| Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8);
    let solid = |c: Color32| [(c, c, Color32::WHITE), (dark(c, 0.88), dark(c, 0.88), Color32::WHITE), (dark(c, 0.78), dark(c, 0.78), Color32::WHITE)];
    let look = match kind {
        _ if !ui.is_enabled() => [(SOFT(), LINE(), DIM()); 3],
        Kind::Main => solid(ACCENT()),
        Kind::Danger => solid(DANGER()),
        Kind::Good => solid(GREEN()),
        Kind::Soft => [(SOFT(), SOFT(), TEXT()), (SOFT_HOVER(), SOFT_HOVER(), TEXT()), (dark(SOFT_HOVER(), 0.92), SOFT_HOVER(), TEXT())],
        Kind::Outline => [(Color32::TRANSPARENT, BAD(), BAD()), (DANGER(), DANGER(), Color32::WHITE), (dark(DANGER(), 0.85), dark(DANGER(), 0.85), Color32::WHITE)],
    };
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(16.0, 8.0);
        let v = ui.visuals_mut();
        v.override_text_color = None;
        for (w, (fill, line, text)) in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active].into_iter().zip(look) {
            (w.weak_bg_fill, w.bg_fill, w.expansion) = (fill, fill, 0.0);
            (w.bg_stroke, w.fg_stroke) = (Stroke::new(1.0, line), Stroke::new(1.0, text));
            w.corner_radius = CornerRadius::same(22);
        }
        add(ui)
    }).inner
}

fn face<'a>(i: &str, label: &str, size: f32) -> Button<'a> {
    let text = strong(label, size);
    if i.is_empty() { Button::new(text) } else { Button::new((ico(i, size + 4.0), text)) }
}

/// Ikonlu ya da ikonsuz (`""`) dugme.
pub fn btn(ui: &mut Ui, kind: Kind, i: &str, label: &str) -> Response {
    styled(ui, kind, |ui| ui.add(face(i, label, 14.5).min_size(vec2(0.0, 38.0)))).on_hover_cursor(CursorIcon::PointingHand)
}

/// Secilebilir kisa dugme (ekran 1, ekran 2, isaret et).
pub fn pick<'a>(ui: &mut Ui, on: bool, what: impl IntoAtoms<'a>) -> Response {
    styled(ui, if on { Kind::Main } else { Kind::Soft }, |ui| {
        ui.spacing_mut().button_padding.x = 12.0;
        ui.add(Button::new(what).min_size(vec2(0.0, 38.0)))
    }).on_hover_cursor(CursorIcon::PointingHand)
}

/// Yan yana tek secim.
pub fn segment(ui: &mut Ui, on: &mut u8, labels: &[(&str, &str)]) -> bool {
    let was = *on;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = (ui.available_width().min(ui.max_rect().width()) - 6.0 * (labels.len() - 1) as f32) / labels.len() as f32;
        for (n, (i, label)) in labels.iter().enumerate() {
            let kind = if *on == n as u8 { Kind::Main } else { Kind::Soft };
            let r = styled(ui, kind, |ui| {
                ui.spacing_mut().button_padding.x = 6.0;
                ui.add_sized(vec2(w, 38.0), face(i, label, 14.0))
            });
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *on = n as u8;
            }
        }
    });
    *on != was
}

/// 0: Windows'a uy, 1: acik, 2: koyu. Baslik cubugu da degisir.
pub fn prefer(ctx: &Context, n: u8) {
    let (t, bar) = match n {
        1 => (ThemePreference::Light, SystemTheme::Light),
        2 => (ThemePreference::Dark, SystemTheme::Dark),
        _ => (ThemePreference::System, SystemTheme::SystemDefault),
    };
    ctx.set_theme(t);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(bar));
}
/// Her karenin basinda: renkler o anki temayi izler.
pub fn follow(ctx: &Context) {
    LIGHT.store(ctx.theme() == Theme::Light, SeqCst);
}

/// Google Material Symbols (Apache 2.0); assets/ikonlar.ttf yalnizca kullanilan ikonlari icerir.
pub mod ikon {
    pub const COMPUTER: &str = "\u{e31e}";
    pub const CONTENT_COPY: &str = "\u{e14d}";
    pub const CHECK: &str = "\u{e668}";
    pub const SETTINGS: &str = "\u{e8b8}";
    pub const GROUP: &str = "\u{ea21}";
    pub const CHAT: &str = "\u{e0c9}";
    pub const SEND: &str = "\u{e163}";
    pub const VISIBILITY: &str = "\u{e8f4}";
    pub const VISIBILITY_OFF: &str = "\u{e8f5}";
    pub const VOLUME_UP: &str = "\u{e050}";
    pub const VOLUME_OFF: &str = "\u{e04f}";
    pub const FULLSCREEN: &str = "\u{e5d0}";
    pub const FULLSCREEN_EXIT: &str = "\u{e5d1}";
    pub const CALL_END: &str = "\u{f0bc}";
    pub const MORE_TIME: &str = "\u{ea5d}";
    pub const SCREEN_SHARE: &str = "\u{e0e2}";
    pub const PERSON_REMOVE: &str = "\u{ef66}";
    pub const CLOSE: &str = "\u{e5cd}";
    pub const LOGIN: &str = "\u{ea77}";
    pub const REFRESH: &str = "\u{e5d5}";
    pub const MEETING_ROOM: &str = "\u{eb4f}";
    pub const ADMIN_PANEL_SETTINGS: &str = "\u{ef3d}";
    pub const TUNE: &str = "\u{e429}";
    pub const STOP_SCREEN_SHARE: &str = "\u{e0e3}";
    pub const DESKTOP_WINDOWS: &str = "\u{e30c}";
    pub const SCHEDULE: &str = "\u{efd6}";
    pub const HISTORY: &str = "\u{e8b3}";
    pub const LIGHT_MODE: &str = "\u{e518}";
    pub const DARK_MODE: &str = "\u{e51c}";
    pub const VIDEOCAM: &str = "\u{e04b}";
    pub const SAVE: &str = "\u{e161}";
    pub const FOLDER_OPEN: &str = "\u{e2c8}";
    pub const DRAW: &str = "\u{e746}";
    pub const SYSTEM_UPDATE_ALT: &str = "\u{e8d7}";
    pub const ATTACH_FILE: &str = "\u{e226}";
    pub const WARNING: &str = "\u{f083}";
    pub const MOUSE: &str = "\u{e323}";
    pub const MENU_BOOK: &str = "\u{ea19}";
    pub const CONTENT_PASTE: &str = "\u{e14f}";
    pub const WEB_ASSET: &str = "\u{e069}";
    pub const MIC: &str = "\u{e31d}";
    pub const MIC_OFF: &str = "\u{e02b}";
    pub const HEADSET_MIC: &str = "\u{e311}";
    pub const STAR: &str = "\u{f09a}";
    pub const SCREEN_RECORD: &str = "\u{f679}";
    pub const VIDEOCAM_OFF: &str = "\u{e04c}";
    pub const SEARCH: &str = "\u{ef7a}";
    pub const KEYBOARD: &str = "\u{e312}";
    pub const ADD_TO_QUEUE: &str = "\u{e05c}";
    pub const SWAP_HORIZ: &str = "\u{e8d4}";
    pub const SELECT_WINDOW: &str = "\u{e6fa}";
    pub const GRID_VIEW: &str = "\u{e9b0}";
    pub const MONITORING: &str = "\u{f190}";
    pub const FRONT_HAND: &str = "\u{e769}";
    pub const EDIT: &str = "\u{f097}";
    pub const ADD_REACTION: &str = "\u{e1d3}";
    pub const THUMB_UP: &str = "\u{f577}";
    pub const FAVORITE: &str = "\u{e87e}";
    pub const CELEBRATION: &str = "\u{ea65}";
    pub const SENTIMENT_VERY_SATISFIED: &str = "\u{e815}";
}

pub fn ico(i: &str, size: f32) -> RichText {
    RichText::new(i).font(FontId::new(size, FontFamily::Name("ikon".into())))
}

/// Ikonlu baslik.
pub fn title(ui: &mut Ui, i: &str, text: &str, size: f32) {
    ui.horizontal(|ui| {
        ui.label(ico(i, size + 4.0).color(ICON()));
        ui.label(strong(text, size));
    });
}

/// Yuvarlak ikon dugmesi; ne yaptigi ustune gelince yazar.
pub fn round(ui: &mut Ui, i: &str, on: bool, enabled: bool, hint: &str) -> Response {
    let color = if !enabled { DIM() } else if on { Color32::WHITE } else { TEXT() };
    let b = Button::new(ico(i, 20.0).color(color)).fill(if on { ACCENT() } else { SOFT() }).corner_radius(19).min_size(vec2(38.0, 38.0));
    let r = ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(9.0, 7.0);
        ui.add_enabled(enabled, b)
    }).inner;
    r.on_hover_text(hint).on_disabled_hover_text(hint)
}

/// Yuzen cubugun yuvarlak simgesi: zeminsiz, seciliyse yumusak mavi.
pub fn dock(ui: &mut Ui, i: &str, on: bool, enabled: bool, hint: &str) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(38.0, 38.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = match (on, enabled && res.hovered()) {
        (true, h) => ACCENT().gamma_multiply(if h { 0.34 } else { 0.24 }),
        (_, true) => SOFT(),
        _ => Color32::TRANSPARENT,
    };
    ui.painter().circle_filled(r.center(), 19.0, fill);
    let c = if !enabled { DIM().gamma_multiply(0.6) } else if on { ICON() } else { TEXT() };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, i, FontId::new(21.0, FontFamily::Name("ikon".into())), c);
    let label = hint.lines().next().unwrap_or_default().to_string();
    res.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, &label));
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint) } else { res.on_hover_text(hint) }
}

/// Sekmede gorunenler: solda yuvarlak resim, simge ya da donen halka; ad; kucuk durum simgeleri; okunmamis mesaj.
pub struct TabFace<'a> { pub icon: Option<&'a str>, pub name: &'a str, pub id: &'a str, pub busy: bool, pub marks: Vec<(&'static str, Color32)>, pub unread: usize, pub hint: String, pub closes: bool }

/// (basildi, kapatildi)
pub fn tab(ui: &mut Ui, on: bool, w: f32, f: &TabFace) -> (bool, bool) {
    let (r, res) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    let hot = res.hovered() || res.contains_pointer();
    let p = ui.painter();
    if on {
        p.rect(r, 17.0, CARD(), Stroke::new(1.5, ACCENT()), StrokeKind::Inside);
    } else {
        p.rect_filled(r, 17.0, if hot { SOFT_HOVER() } else { SOFT() });
    }
    let c = pos2(r.left() + 18.0, r.center().y);
    if f.busy {
        ui.put(Rect::from_center_size(c, vec2(18.0, 18.0)), Spinner::new().size(18.0).color(ACCENT()));
    } else if let Some(i) = f.icon {
        p.text(c, Align2::CENTER_CENTER, i, ico_font(19.0), if on { ICON() } else { DIM() });
    } else {
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_center_size(c, vec2(24.0, 24.0))), |ui| avatar(ui, f.name, f.id, 24.0));
    }
    let mut right = r.right() - 10.0;
    let (mut shut, mut dot) = (false, None);
    // Dar sekmede kapatma isareti yalnizca ondekinde durur, yanlislikla basilmasin.
    if f.closes && (on || hot && w > 110.0) {
        let x = Rect::from_center_size(pos2(r.right() - 17.0, r.center().y), vec2(24.0, 24.0));
        let b = ui.interact(x, res.id.with("kapat"), Sense::click());
        if b.hovered() {
            ui.painter().circle_filled(x.center(), 12.0, DANGER());
        }
        ui.painter().text(x.center(), Align2::CENTER_CENTER, ikon::CLOSE, ico_font(16.0), if b.hovered() { Color32::WHITE } else { DIM() });
        b.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} sekmesini kapat", f.name)));
        shut = b.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Bu bağlantıyı kapat").clicked();
        right = x.left() - 2.0;
    }
    let p = ui.painter();
    // Dar sekmede sigmayan isaretler tek bir noktaya iner.
    let fits = |right: f32| right - 18.0 >= r.left() + 32.0;
    if f.unread > 0 && !fits(right) {
        dot = Some(ACCENT());
    } else if f.unread > 0 {
        let n = if f.unread > 9 { "9+".into() } else { f.unread.to_string() };
        let b = Rect::from_center_size(pos2(right - 9.0, r.center().y), vec2(18.0, 18.0));
        p.rect_filled(b, 9.0, ACCENT());
        p.text(b.center(), Align2::CENTER_CENTER, n, FontId::new(11.0, bold()), Color32::WHITE);
        right = b.left() - 4.0;
    }
    for (i, color) in &f.marks {
        if !fits(right) {
            dot = Some(*color);
            continue;
        }
        p.text(pos2(right - 8.0, r.center().y), Align2::CENTER_CENTER, *i, ico_font(15.0), *color);
        right -= 19.0;
    }
    if let Some(c) = dot {
        p.circle(pos2(r.left() + 28.0, r.top() + 9.0), 4.5, c, Stroke::new(1.5, CARD()));
    }
    let text = Rect::from_min_max(pos2(r.left() + 36.0, r.top()), pos2(right, r.bottom()));
    if text.width() > 14.0 {
        let job = Label::new(RichText::new(f.name).font(FontId::new(13.5, bold())).color(if on { TEXT() } else { DIM() })).truncate().selectable(false).sense(Sense::hover());
        ui.scope_builder(UiBuilder::new().max_rect(text).layout(Layout::left_to_right(Align::Center)), |ui| ui.add(job));
    }
    res.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, f.name));
    let middle = res.middle_clicked() && f.closes;
    let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(&f.hint);
    (res.clicked() && !shut, shut || middle)
}

/// Sekmelerin sagindaki "yeni baglanti". Yer varsa adi da yazar.
pub fn plus(ui: &mut Ui, wide: bool, enabled: bool, hint: &str) -> bool {
    let label = "Yeni bağlantı";
    let (r, res) = ui.allocate_exact_size(vec2(if wide { 142.0 } else { 40.0 }, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    let c = if enabled { TEXT() } else { DIM().gamma_multiply(0.6) };
    ui.painter().rect_filled(r, 17.0, if enabled && res.hovered() { SOFT_HOVER() } else { SOFT() });
    let x = if wide { r.left() + 20.0 } else { r.center().x };
    ui.painter().text(pos2(x, r.center().y), Align2::CENTER_CENTER, ikon::ADD_TO_QUEUE, ico_font(19.0), if enabled { ICON() } else { c });
    if wide {
        ui.painter().text(pos2(r.left() + 36.0, r.center().y), Align2::LEFT_CENTER, label, FontId::new(13.5, bold()), c);
    }
    res.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint).clicked() } else { res.on_hover_text(hint); false }
}

/// Telefonlardaki alt menu gibi: ustte simge, altta kisa adi. Acikken simgenin arkasi mavidir.
pub fn tile(ui: &mut Ui, i: &str, label: &str, on: bool, enabled: bool, hint: &str) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(66.0, 50.0), if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool(res.id, on);
    let pill = Rect::from_center_size(pos2(r.center().x, r.top() + 15.0), vec2(48.0, 28.0));
    let off = if enabled && res.hovered() { SOFT() } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(pill, 14.0, off.lerp_to_gamma(ACCENT(), t));
    let c = if !enabled { DIM().gamma_multiply(0.6) } else { TEXT().lerp_to_gamma(Color32::WHITE, t) };
    ui.painter().text(pill.center(), Align2::CENTER_CENTER, i, ico_font(20.0), c);
    let c = if !enabled { DIM().gamma_multiply(0.6) } else if on { TEXT() } else { DIM() };
    ui.painter().text(pos2(r.center().x, r.bottom() - 9.0), Align2::CENTER_CENTER, label, FontId::proportional(12.0), c);
    if res.has_focus() {
        ui.painter().rect_stroke(r, 12.0, Stroke::new(1.5, TEXT()), StrokeKind::Inside);
    }
    res.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint).clicked() } else { res.on_hover_text(hint); false }
}

/// Menude tek secimlik satir: secili olanin saginda onay isareti.
pub fn menu_row(ui: &mut Ui, on: bool, label: &str) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if on || res.hovered() {
        ui.painter().rect_filled(r, 9.0, if on { ACCENT().gamma_multiply(0.18) } else { SOFT() });
    }
    ui.painter().text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.5), TEXT());
    if on {
        ui.painter().text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, ikon::CHECK, FontId::new(19.0, FontFamily::Name("ikon".into())), ICON());
    }
    res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, label));
    res.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Goruntulu gorusme programlarindaki gibi cift dugme: simge acar kapatir, yanindaki ok aygit sectirir.
pub fn split(ui: &mut Ui, i: &str, on: bool, enabled: bool, hint: &str, more: &str) -> (Response, Response) {
    let (r, _) = ui.allocate_exact_size(vec2(64.0, 38.0), Sense::hover());
    let (a, b) = r.split_left_right_at_x(r.left() + 38.0);
    let id = ui.scope_id().with(more);
    let main = ui.interact(a, id.with(0), if enabled { Sense::click() } else { Sense::hover() });
    let arrow = ui.interact(b, id.with(1), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 19.0, if arrow.hovered() { LINE() } else { SOFT() });
    let fill = match (on, enabled && main.hovered()) {
        (true, h) => ACCENT().gamma_multiply(if h { 0.85 } else { 1.0 }),
        (_, true) => LINE(),
        _ => SOFT(),
    };
    p.circle_filled(a.center(), 19.0, fill);
    let c = if !enabled { DIM().gamma_multiply(0.6) } else if on { Color32::WHITE } else { TEXT() };
    p.text(a.center(), Align2::CENTER_CENTER, i, FontId::new(21.0, FontFamily::Name("ikon".into())), c);
    let o = b.center() - vec2(2.0, 0.0);
    p.add(eframe::egui::Shape::convex_polygon(vec![o + vec2(-4.5, -2.5), o + vec2(4.5, -2.5), o + vec2(0.0, 3.0)], TEXT(), Stroke::NONE));
    let label = hint.lines().next().unwrap_or_default().to_string();
    main.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, &label));
    arrow.widget_info(|| WidgetInfo::labeled(Role::Button, true, more));
    let main = if enabled { main.on_hover_cursor(CursorIcon::PointingHand) } else { main };
    (main.on_hover_text(hint), arrow.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(more))
}

/// Cubugun sonundaki genis kirmizi dugme.
pub fn hang_up(ui: &mut Ui, hint: &str) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(68.0, 38.0), Sense::click());
    ui.painter().rect_filled(r, 19.0, if res.hovered() { DANGER().gamma_multiply(0.82) } else { DANGER() });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, ikon::CALL_END, FontId::new(21.0, FontFamily::Name("ikon".into())), Color32::WHITE);
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, hint));
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}

/// Cubuktaki uc nokta. `dot`: menude acik kalan bir sey var.
pub fn more(ui: &mut Ui, dot: bool, hint: &str) -> Response {
    let res = dock(ui, "", false, true, hint);
    let c = res.rect.center();
    for y in [-6.0, 0.0, 6.0] {
        ui.painter().circle_filled(c + vec2(0.0, y), 2.1, TEXT());
    }
    if dot {
        ui.painter().circle_filled(c + vec2(10.0, -10.0), 4.0, ACCENT());
    }
    res
}

/// Cubuktaki dugme obekleri arasina ince cizgi.
pub fn gap(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(13.0, 38.0), Sense::hover());
    ui.painter().vline(r.center().x, r.shrink2(vec2(0.0, 9.0)).y_range(), Stroke::new(1.0, LINE()));
}

/// Menudeki is: solda simge, yaninda adi.
pub fn menu_do(ui: &mut Ui, i: &str, label: &str, on: bool, enabled: bool, hint: &str) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), if enabled { Sense::click() } else { Sense::hover() });
    if on || enabled && res.hovered() {
        ui.painter().rect_filled(r, 10.0, if on { ACCENT().gamma_multiply(0.18) } else { SOFT() });
    }
    let c = if enabled { TEXT() } else { DIM().gamma_multiply(0.7) };
    ui.painter().text(r.left_center() + vec2(20.0, 0.0), Align2::CENTER_CENTER, i, ico_font(20.0), if on { ICON() } else { c });
    ui.painter().text(r.left_center() + vec2(40.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.5), c);
    res.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, label));
    let res = if hint.is_empty() { res } else { res.on_hover_text(hint) };
    if enabled { res.on_hover_cursor(CursorIcon::PointingHand).clicked() } else { false }
}

/// Kucuk "1 | 2" secimi (karsidaki ekranlar).
pub fn mini(ui: &mut Ui, on: u8, n: u8) -> Option<u8> {
    let mut got = None;
    Frame::new().fill(SOFT()).corner_radius(15).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for i in 0..n {
            let (r, res) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
            if on == i {
                ui.painter().rect_filled(r, 13.0, ACCENT());
            } else if res.hovered() {
                ui.painter().rect_filled(r, 13.0, SOFT_HOVER());
            }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, i + 1, FontId::new(13.5, bold()), if on == i { Color32::WHITE } else { TEXT() });
            let hint = format!("Ekran {}", i + 1);
            res.widget_info(|| WidgetInfo::selected(Role::Button, true, on == i, &hint));
            if res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(&hint).clicked() {
                got = Some(i);
            }
        }
    });
    got
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn setup(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let fallback = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let dir = std::env::var("WINDIR").unwrap_or("C:\\Windows".into());
    // Renkli emoji Windows'un kendi yazi tipinden cizilir; programa resim eklenmez.
    let emoji = std::fs::read(format!("{dir}\\Fonts\\seguiemj.ttf")).is_ok_and(|b| {
        f.font_data.insert("emoji".into(), Arc::new(FontData::from_owned(b)));
        true
    });
    for (name, file, fam) in [("segoe", "segoeui.ttf", FontFamily::Proportional), ("segoe-bold", "seguisb.ttf", bold())] {
        let mut list = fallback.clone();
        if emoji {
            list.insert(0, "emoji".into());
        }
        if let Ok(b) = std::fs::read(format!("{dir}\\Fonts\\{file}")) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            list.insert(0, name.into());
        }
        f.families.insert(fam, list);
    }
    f.font_data.insert("ikon".into(), Arc::new(FontData::from_static(include_bytes!("../assets/ikonlar.ttf"))));
    f.families.insert(FontFamily::Name("ikon".into()), vec!["ikon".into()]);
    ctx.set_fonts(f);
    for theme in [Theme::Light, Theme::Dark] {
        LIGHT.store(theme == Theme::Light, SeqCst);
        ctx.style_mut_of(theme, dress);
    }
}

fn dress(s: &mut Style) {
        for (_, font) in s.text_styles.iter_mut() {
            font.size = font.size.max(14.5);
        }
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = BG();
        v.window_fill = CARD();
        v.window_stroke = Stroke::new(1.0, LINE());
        v.extreme_bg_color = FIELD();
        v.override_text_color = Some(TEXT());
        v.weak_text_color = Some(DIM());
        v.selection.bg_fill = ACCENT();
        v.selection.stroke = Stroke::new(1.5, ACCENT());
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(12);
        }
        v.widgets.inactive.weak_bg_fill = SOFT();
        v.widgets.inactive.bg_fill = SOFT();
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE());
        v.widgets.hovered.weak_bg_fill = SOFT_HOVER();
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, DIM());
        v.widgets.active.weak_bg_fill = SOFT_HOVER();
}

pub fn txt(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).size(size)
}
pub fn strong(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).font(FontId::new(size, bold()))
}
pub fn dim(s: impl Into<String>) -> RichText {
    RichText::new(s).size(13.5).color(DIM())
}

pub fn card<R>(ui: &mut Ui, min_h: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().fill(CARD()).stroke(Stroke::new(1.0, LINE())).corner_radius(20).inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(min_h);
            ui.vertical(add).inner
        }).inner
}

/// Ortada acilan pencerelerin cercevesi.
pub fn dialog() -> Frame {
    Frame::new().fill(CARD()).stroke(Stroke::new(1.0, LINE())).corner_radius(22).inner_margin(24)
}

/// Numarali aciklama satiri.
pub fn step(ui: &mut Ui, n: usize, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 12.0, SOFT());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, n.to_string(), FontId::new(13.5, bold()), TEXT());
        ui.add(Label::new(txt(text, 14.5)).wrap());
    });
}

/// Tam genislikte dugme.
pub fn wide(ui: &mut Ui, label: &str, kind: Kind, enabled: bool) -> Response {
    wide_ico(ui, "", label, kind, enabled)
}

pub fn wide_ico(ui: &mut Ui, i: &str, label: &str, kind: Kind, enabled: bool) -> Response {
    let size = vec2(ui.available_width(), 44.0);
    ui.add_enabled_ui(enabled, |ui| styled(ui, kind, |ui| ui.add_sized(size, face(i, label, 16.0)))).inner.on_hover_cursor(CursorIcon::PointingHand)
}

/// Yazinin yaninda duran kucuk duzenle dugmesi.
pub fn pencil(ui: &mut Ui, hint: &str) -> Response {
    ui.add(Button::new(ico(ikon::EDIT, 18.0).color(DIM())).frame(false).min_size(vec2(28.0, 28.0))).on_hover_text(hint).on_hover_cursor(CursorIcon::PointingHand)
}

pub fn field(ui: &mut Ui, s: &mut String, hint: &str, width: f32) -> Response {
    ui.add(TextEdit::singleline(s).hint_text(RichText::new(hint).color(DIM())).font(FontId::proportional(15.0))
        .margin(Margin::symmetric(12, 10)).desired_width(width))
}

/// Sifre kutusu ve yaninda goster/gizle.
pub fn secret(ui: &mut Ui, s: &mut String, peek: &mut bool, hint: &str) -> Response {
    ui.horizontal(|ui| {
        let w = ui.available_width() - 48.0;
        let r = ui.add(TextEdit::singleline(s).password(!*peek).hint_text(RichText::new(hint).color(DIM())).font(FontId::proportional(15.0))
            .margin(Margin::symmetric(12, 10)).desired_width(w));
        let eye = if *peek { (ikon::VISIBILITY_OFF, "Gizle") } else { (ikon::VISIBILITY, "Göster") };
        if round(ui, eye.0, false, true, eye.1).clicked() {
            *peek = !*peek;
        }
        r
    }).inner
}

/// Ismin bas harfiyle renkli daire; renk koda baglidir, isim taklit edilse de degisir.
/// Avatarin sag altindaki yesil nokta.
pub fn online(ui: &mut Ui, r: Rect) {
    let c = r.right_bottom() - vec2(5.0, 5.0);
    ui.painter().circle(c, 5.5, OK(), Stroke::new(2.0, CARD()));
    ui.interact(r, ui.scope_id().with("cevrimici"), Sense::hover()).on_hover_text("Çevrimiçi");
}

pub fn avatar(ui: &mut Ui, name: &str, id: &str, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    initial(ui.painter(), r.center(), name, id, size);
}

fn initial(p: &Painter, at: Pos2, name: &str, id: &str, size: f32) {
    let h = id.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    const C: [(u8, u8, u8); 7] = [(92, 107, 242), (22, 140, 130), (196, 86, 48), (168, 74, 190), (38, 130, 78), (204, 62, 108), (30, 124, 184)];
    let (cr, cg, cb) = C[(h % 7) as usize];
    let c = Color32::from_rgb(cr, cg, cb);
    p.circle_filled(at, size / 2.0, c);
    let ch = name.chars().next().map(|c| match c { 'i' => "İ".to_string(), c => c.to_uppercase().to_string() }).unwrap_or("?".into());
    p.text(at, Align2::CENTER_CENTER, ch, FontId::new(size * 0.45, bold()), Color32::WHITE);
}

/// Tepkiler: (simge, adi, rengi). Sira proto::MOODS ile ayni, 2'den baslar.
pub const MOOD: [(&str, &str, Color32); 4] = [
    (ikon::THUMB_UP, "Beğendim", Color32::from_rgb(77, 148, 255)),
    (ikon::FAVORITE, "Bayıldım", Color32::from_rgb(244, 84, 116)),
    (ikon::SENTIMENT_VERY_SATISFIED, "Güldüm", Color32::from_rgb(240, 176, 40)),
    (ikon::CELEBRATION, "Kutluyorum", Color32::from_rgb(164, 112, 240)),
];

/// Tepkiler sol altta belirip yukselir, sonra kaybolur. Tiklamalara engel olmaz.
/// `still`: altta yazi ve dugme var; yukselmez, son ucu ortada tek sira durur.
pub fn moods(ctx: &Context, area: Rect, still: bool, list: &[crate::room::Mood]) {
    let life = crate::proto::MOOD_FOR.as_secs_f32();
    let p = ctx.layer_painter(eframe::egui::LayerId::new(eframe::egui::Order::Foreground, Id::unique("tepkiler"))).with_clip_rect(area);
    let list = if still { &list[list.len().saturating_sub(3)..] } else { list };
    let col = ((area.width() - 32.0) / 3.0).clamp(60.0, 124.0);
    for (i, (name, kind, at, n)) in list.iter().enumerate() {
        let t = at.elapsed().as_secs_f32() / life;
        let Some((icon, _, c)) = MOOD.get(usize::from(*kind).wrapping_sub(2)).filter(|_| t < 1.0) else { continue };
        let a = (t * 8.0).min(1.0) * ((1.0 - t) * 3.0).min(1.0);
        // Ust uste gelenler yan yana durur; sigmayan ad kisalir.
        let mut job = text::LayoutJob::simple_singleline(crate::proto::nick_of(name).into(), FontId::new(13.0, bold()), Color32::WHITE);
        job.wrap = text::TextWrapping::truncate_at_width(col - 54.0);
        let g = p.layout_job(job);
        let w = g.rect.width() + 50.0;
        let r = if still {
            Rect::from_min_size(pos2(area.center().x + (i as f32 - list.len() as f32 / 2.0) * col, area.bottom() - 44.0), vec2(w, 36.0))
        } else {

            Rect::from_min_size(pos2(area.left() + 16.0 + f32::from(*n) * col, area.bottom() - 52.0 - t * (area.height() * 0.4).min(170.0)), vec2(w, 36.0))
        };
        p.rect_filled(r, 18.0, Color32::from_black_alpha((170.0 * a) as u8));
        p.text(r.left_center() + vec2(20.0, 0.0), Align2::CENTER_CENTER, icon, ico_font(22.0), c.gamma_multiply(a));
        p.galley(pos2(r.left() + 37.0, r.center().y - g.rect.height() / 2.0), g, Color32::WHITE.gamma_multiply(a));
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Renkli tepki dugmesi.
pub fn mood(ui: &mut Ui, kind: usize) -> Response {
    let (i, name, c) = MOOD[kind];
    let (r, res) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
    if res.hovered() {
        ui.painter().circle_filled(r.center(), 22.0, SOFT());
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, i, ico_font(if res.hovered() { 30.0 } else { 27.0 }), c);
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name)
}

/// Cubuktaki simgenin kosesindeki sayi (okunmamis mesaj).
pub fn badge(ui: &Ui, at: Rect, n: usize) {
    if n > 0 {
        let c = at.right_top() + vec2(-8.0, 8.0);
        ui.painter().circle_filled(c, 8.5, ACCENT());
        ui.painter().text(c, Align2::CENTER_CENTER, if n > 9 { "9+".into() } else { n.to_string() }, FontId::new(10.5, bold()), Color32::WHITE);
    }
}

/// Odadaki bir kisinin kutusu.
pub struct Seat<'a> {
    pub name: &'a str,
    /// Bas harfi ve rengi bundan gelir ("Sen" yazan kutuda gercek adim).
    pub who: &'a str,
    /// Kamerasi acik; goruntusu geldiyse resmi.
    pub cam: bool,
    pub tex: Option<eframe::egui::TextureId>,
    pub mirror: bool,
    pub talking: bool,
    /// None: sesli konusmaya katilamiyor.
    pub mic: Option<bool>,
    pub hand: bool,
}

/// Kisi kutusu: kamera ya da bas harfi, altta adi, ustte kaldirdigi el.
pub fn seat(ui: &mut Ui, size: Vec2, s: &Seat) -> Response {
    let (r, res) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter().with_clip_rect(r.expand(3.0).intersect(ui.clip_rect()));
    if s.cam {
        picture(ui, &p, r, s.tex, s.mirror);
    } else {
        p.rect(r, 14.0, if res.hovered() { SOFT_HOVER() } else { SOFT() }, Stroke::new(1.0, LINE()), StrokeKind::Inside);
        initial(&p, r.center() - vec2(0.0, 9.0), s.who, s.who, (size.y * 0.46).min(54.0));
    }
    if s.talking {
        p.rect_stroke(r, 14.0, Stroke::new(2.5, OK()), StrokeKind::Inside);
    }
    label(ui, r, s.name, s.mic != Some(false));
    if s.hand {
        let c = r.right_top() + vec2(-20.0, 20.0);
        p.circle_filled(c, 13.0, Color32::from_rgb(240, 176, 40));
        p.text(c, Align2::CENTER_CENTER, ikon::FRONT_HAND, ico_font(16.0), Color32::from_rgb(40, 28, 0));
    }
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}{}", s.name, if s.hand { ", el kaldırdı" } else { "" })));
    res
}

/// Kamera kutusu: goruntu ya da bas harf, altta adi. `mirror`: kendi goruntum aynadaki gibi.
pub fn cam_box(ui: &mut Ui, size: Vec2, tex: Option<eframe::egui::TextureId>, name: &str, mirror: bool, talking: bool, mic: bool) -> Response {
    let (r, res) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().with_clip_rect(r.expand(3.0).intersect(ui.clip_rect()));
    picture(ui, &p, r, tex, mirror);
    if talking {
        p.rect_stroke(r, 14.0, Stroke::new(2.5, OK()), eframe::egui::StrokeKind::Inside);
    }
    label(ui, r, name, mic);
    res.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{name} kamerası")));
    res
}

fn picture(ui: &Ui, p: &Painter, r: Rect, tex: Option<eframe::egui::TextureId>, mirror: bool) {
    p.rect_filled(r, 14.0, Color32::from_rgb(38, 42, 52));
    match tex {
        Some(t) => {
            // Kutu 16:9'dan darsa goruntu ezilmez, yanlari kesilir.
            let cut = ((1.0 - r.aspect_ratio() * 9.0 / 16.0) / 2.0).clamp(0.0, 0.4);
            let (a, b) = if mirror { (1.0 - cut, cut) } else { (cut, 1.0 - cut) };
            eframe::egui::Image::new((t, r.size())).corner_radius(14).uv(Rect::from_min_max(pos2(a, 0.0), pos2(b, 1.0))).paint_at(ui, r);
        }
        None => { p.text(r.center() - vec2(0.0, 8.0), Align2::CENTER_CENTER, ikon::VIDEOCAM, FontId::new(26.0, FontFamily::Name("ikon".into())), Color32::from_gray(150)); }
    }
}

/// Kutunun altindaki ad; mikrofonu kapaliysa isaretiyle.
fn label(ui: &Ui, r: Rect, name: &str, mic: bool) {
    let size = r.size();
    let g = ui.painter().layout(name.into(), FontId::new(12.5, bold()), Color32::WHITE, size.x - 46.0);
    let h = 20.0;
    let b = Rect::from_min_size(pos2(r.left() + 7.0, r.bottom() - h - 7.0), vec2(g.rect.width().min(size.x - 46.0) + if mic { 14.0 } else { 32.0 }, h));
    let p = ui.painter().with_clip_rect(b.intersect(ui.clip_rect()));
    p.rect_filled(b, 10.0, Color32::from_black_alpha(150));
    if !mic {
        p.text(b.left_center() + vec2(7.0, 0.0), Align2::LEFT_CENTER, ikon::MIC_OFF, FontId::new(14.0, FontFamily::Name("ikon".into())), Color32::from_gray(210));
    }
    p.galley(pos2(b.left() + if mic { 7.0 } else { 25.0 }, b.center().y - g.rect.height().min(18.0) / 2.0), g, Color32::WHITE);
}

/// Kucuk sohbet kutusu. Gonderilen yaziyi dondurur.
pub fn chat(ui: &mut Ui, lines: &[crate::net::Said], draft: &mut String, height: f32, empty: &str) -> Option<String> {
    Frame::new().fill(FIELD()).corner_radius(14).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if lines.is_empty() {
                ui.label(dim(empty));
            }
            let mut old: Option<&crate::net::Said> = None;
            for line in lines {
                let (from, text, at) = line;
                if old.is_none_or(|o| !o.2.same_day(at)) {
                    ui.vertical_centered(|ui| ui.label(dim(at.date()).size(12.0)));
                }
                if from.is_empty() {
                    ui.label(dim(format!("{}  {text}", at.clock())).size(12.5));
                } else {
                    // Ayni kisinin ayni dakikada yazdiklari tek basligin altinda durur.
                    if old.is_none_or(|o| (&o.0, o.2) != (from, *at)) {
                        ui.add_space(3.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 18.0), Layout::right_to_left(Align::Center), |ui| {
                            ui.label(dim(at.clock()).size(12.0));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(strong(from, 13.5)).truncate()));
                        });
                    }
                    ui.label(txt(text, 14.0));
                }
                old = Some(line);
            }
        });
    });
    let (r, press) = ui.horizontal(|ui| {
        let w = ui.available_width() - 2.0 * (38.0 + ui.spacing().item_spacing.x) - 2.0;
        let r = field(ui, draft, "Mesaj yaz", w);
        emojis(ui, draft, r.id);
        (r, round(ui, ikon::SEND, false, true, "Gönder").clicked())
    }).inner;
    if draft.chars().count() > crate::proto::MAX_CHAT {
        *draft = draft.chars().take(crate::proto::MAX_CHAT).collect();
    }
    if press || r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        r.request_focus();
        let t = crate::proto::clean_text(&std::mem::take(draft));
        return Some(t).filter(|t| !t.is_empty());
    }
    None
}

/// Her dilde anlasilan, Windows 10'un yazi tipinde bulunan isaretler.
pub const EMOJI: [&str; 32] = [
    "😀", "😂", "🤣", "😊", "😍", "😘", "😎", "😉", "🤔", "😅", "😢", "😭", "😡", "😱", "😴", "🙄",
    "👍", "👎", "👏", "🙏", "👋", "💪", "👌", "🤝", "💙", "🔥", "🎉", "🌟", "✅", "❌", "🍵", "🎮",
];

/// Mesaj kutusunun yanindaki emoji dugmesi: secilen, imlecin oldugu yere girer.
fn emojis(ui: &mut Ui, draft: &mut String, edit: Id) {
    let b = round(ui, ikon::SENTIMENT_VERY_SATISFIED, false, true, "Emoji");
    #[cfg(feature = "onizleme")]
    if std::env::var("CEMOTEX_EMOJI").is_ok() {
        eframe::egui::Popup::open_id(ui.ctx(), eframe::egui::Popup::default_response_id(&b));
    }
    let card = Frame::new().fill(CARD()).stroke(Stroke::new(1.0, LINE())).corner_radius(16).inner_margin(10);
    eframe::egui::Popup::menu(&b).gap(10.0).close_behavior(eframe::egui::PopupCloseBehavior::CloseOnClickOutside).frame(card).show(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for row in EMOJI.chunks(8) {
            ui.horizontal(|ui| for e in row {
                let (r, res) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
                if res.hovered() || res.has_focus() {
                    ui.painter().rect_filled(r, 10.0, SOFT());
                }
                ui.painter().text(r.center(), Align2::CENTER_CENTER, *e, FontId::proportional(20.0), TEXT());
                res.widget_info(|| WidgetInfo::labeled(Role::Button, true, *e));
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    put_at_cursor(ui.ctx(), edit, draft, e);
                }
            });
        }
    });
}

pub(crate) fn put_at_cursor(ctx: &Context, edit: Id, draft: &mut String, e: &str) {
    use eframe::egui::text::{CCursor, CCursorRange};
    let n = draft.chars().count();
    let mut st = eframe::egui::text_edit::TextEditState::load(ctx, edit).unwrap_or_default();
    let (a, b) = st.cursor.char_range().map_or((n, n), |r| {
        let [a, b] = r.sorted_cursors();
        (a.index.0.min(n), b.index.0.min(n))
    });
    if n - (b - a) + e.chars().count() > crate::proto::MAX_CHAT {
        return;
    }
    *draft = draft.chars().take(a).chain(e.chars()).chain(draft.chars().skip(b)).collect();
    st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(a + e.chars().count()))));
    st.store(ctx, edit);
    ctx.memory_mut(|m| m.request_focus(edit));
}

/// Belirgin ac/kapa anahtari.
pub fn toggle<'a>(on: &'a mut bool, label: &'a str) -> impl Widget + 'a {
    move |ui: &mut Ui| {
        let enabled = ui.is_enabled();
        let color = if enabled { TEXT() } else { DIM() };
        let g = ui.painter().layout(label.into(), FontId::proportional(15.0), color, (ui.available_width() - 48.0).max(60.0));
        let size = vec2(46.0 + g.size().x, g.size().y.max(24.0));
        let (r, mut resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *on, label));
        let t = ui.ctx().animate_bool(resp.id, *on);
        let track = Rect::from_min_size(pos2(r.left(), r.center().y - 10.0), vec2(36.0, 20.0));
        let off = if resp.hovered() { DIM() } else { SWITCH_OFF() };
        let fill = off.lerp_to_gamma(ACCENT(), t);
        let k = if enabled { 1.0 } else { 0.45 };
        ui.painter().rect_filled(track, 10.0, fill.gamma_multiply(k));
        ui.painter().circle_filled(pos2(track.left() + 10.0 + 16.0 * t, track.center().y), 7.0, Color32::WHITE.gamma_multiply(k));
        if resp.has_focus() {
            ui.painter().rect_stroke(track.expand(2.0), 12.0, Stroke::new(1.5, TEXT()), StrokeKind::Outside);
        }
        ui.painter().galley(pos2(r.left() + 46.0, r.center().y - g.size().y / 2.0), g, color);
        resp.on_hover_cursor(CursorIcon::PointingHand)
    }
}

/// Aciklamali secenek satiri (tek secim).
pub fn choice(ui: &mut Ui, on: bool, enabled: bool, title: &str, desc: &str, color: Color32) -> bool {
    let (fill, line) = if on { (SOFT(), color) } else { (FIELD(), LINE()) };
    let r = Frame::new().fill(fill).stroke(Stroke::new(if on { 1.5 } else { 1.0 }, line)).corner_radius(14).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
            ui.painter().circle_stroke(r.center(), 7.0, Stroke::new(1.5, if on { color } else { DIM() }));
            if on {
                ui.painter().circle_filled(r.center(), 3.8, color);
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(strong(title, 15.0).color(if enabled { TEXT() } else { DIM() }));
                ui.label(dim(desc));
            });
        });
    }).response;
    let r = r.interact(if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        r.clone().on_hover_cursor(CursorIcon::PointingHand);
    }
    enabled && r.clicked()
}

pub fn status(ui: &mut Ui, text: &str, color: Color32) {
    Frame::new().fill(CARD()).stroke(Stroke::new(1.0, LINE())).corner_radius(20).inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            // Sagdan sola yerlesimde cagrilir: once yazi, solunda nokta.
            ui.label(txt(text, 13.5));
            let (r, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.5, color);
        });
    });
}

const LOGO: &[u8] = include_bytes!("../assets/logo.png");

pub fn ico_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ikon".into()))
}
pub fn icon() -> IconData {
    eframe::icon_data::from_png_bytes(LOGO).unwrap_or_default()
}

pub fn logo_texture(ctx: &Context) -> TextureHandle {
    let i = icon();
    let img = ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
    ctx.load_texture("logo", img, TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR })
}

pub fn logo(ui: &mut Ui, tex: &TextureHandle, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// Onizleme resimlerinde gercek ekran yerine cizilmis manzara; asil programda goruntuye dokunmaz.
#[cfg(not(feature = "onizleme"))]
pub fn scene<T>(img: T) -> T {
    img
}
#[cfg(feature = "onizleme")]
pub fn scene<T: From<ColorImage>>(img: T) -> T {
    if std::env::var("CEMOTEX_MANZARA").is_err() {
        return img;
    }
    let (w, h) = (1280usize, 720usize);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let px = (0..w * h).map(|i| {
        let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        let mut c = mix([46.0, 58.0, 120.0], [250.0, 170.0, 130.0], y * 1.5);
        let d = ((x - 0.7).powi(2) * 3.16 + (y - 0.42).powi(2)).sqrt();
        c = mix([255.0, 236.0, 190.0], c, (d - 0.06) * 60.0);
        for (k, (base, amp, f, ph, col)) in [(0.56, 0.07, 7.0, 0.4, [120.0, 92.0, 140.0]), (0.68, 0.06, 10.0, 2.0, [70.0, 66.0, 116.0]), (0.82, 0.05, 6.0, 4.0, [34.0, 42.0, 78.0])].into_iter().enumerate() {
            let top = base + amp * (x * f + ph).sin() + 0.02 * (x * f * 2.7 + k as f32).sin();
            c = mix(c, col, (y - top) * h as f32);
        }
        Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8)
    }).collect();
    ColorImage::new([w, h], px).into()
}
