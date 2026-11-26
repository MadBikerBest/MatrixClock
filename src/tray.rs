//! Значок фонового режима X в трее: StatusNotifierItem (D-Bus, крейт ksni) — его
//! показывают панели XFCE, KDE, LXQt, waybar, GNOME с расширением AppIndicator.
//! Пункты меню отправляют команды демону по каналу.

use crate::config::{Config, Language, Rgb, parse_color};
use ksni::menu::{MenuItem, StandardItem, SubMenu};
use std::sync::mpsc::Sender;

#[derive(Clone, Copy)]
pub enum Cmd {
    /// Запустить скринсейвер сейчас.
    Start,
    /// Не запускать по простою: столько минут, None — до возобновления.
    Pause(Option<u32>),
    Resume,
    Settings,
    Quit,
}

const PAUSED: Rgb = (0x90, 0x90, 0x90);

pub struct Tray {
    tx: Sender<Cmd>,
    ru: bool,
    idle_minutes: u32,
    icons: [Vec<ksni::Icon>; 2], // обычный, пауза
    /// Пауза: Some("15:30") — до этого времени, Some("") — до возобновления.
    pub paused: Option<String>,
}

impl Tray {
    pub fn new(tx: Sender<Cmd>, cfg: &Config) -> Tray {
        let mut t = Tray { tx, ru: false, idle_minutes: 0, icons: [vec![], vec![]], paused: None };
        t.apply(cfg);
        t
    }

    /// Настройки изменились: язык, время простоя, цвет значка.
    pub fn apply(&mut self, cfg: &Config) {
        self.ru = crate::info::resolve(cfg.general.language) == Language::Ru;
        self.idle_minutes = cfg.general.idle_minutes;
        let color = parse_color(&cfg.colors.color).unwrap_or((0, 0xff, 0x41));
        self.icons = [pixmaps(color), pixmaps(PAUSED)];
    }

    fn t(&self, ru: &'static str, en: &'static str) -> &'static str {
        if self.ru { ru } else { en }
    }

    fn pause_text(&self) -> Option<String> {
        self.paused.as_ref().map(|p| match p.as_str() {
            "" => self.t("до возобновления", "until resumed").to_string(),
            p => format!("{} {p}", self.t("до", "until")),
        })
    }
}

fn item(label: &str, cmd: Cmd) -> MenuItem<Tray> {
    StandardItem {
        label: label.into(),
        activate: Box::new(move |t: &mut Tray| {
            let _ = t.tx.send(cmd);
        }),
        ..Default::default()
    }
    .into()
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "matrixclock".into()
    }

    fn title(&self) -> String {
        "MatrixClock".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons[self.paused.is_some() as usize].clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let description = match self.pause_text() {
            Some(p) => format!("{} {p}", self.t("Пауза", "Paused")),
            None => format!("{} {} {}", self.t("Заставка через", "Screensaver after"), self.idle_minutes, self.t("мин простоя", "min idle")),
        };
        ksni::ToolTip { title: "MatrixClock".into(), description, ..Default::default() }
    }

    /// Щелчок по значку — настройки.
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Cmd::Settings);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let t = |ru, en| self.t(ru, en);
        let mut menu = vec![item(t("Запустить заставку", "Start screensaver"), Cmd::Start)];
        match self.pause_text() {
            Some(p) => menu.push(item(&format!("{} ({} {p})", t("Возобновить", "Resume"), t("пауза", "paused")), Cmd::Resume)),
            None => menu.push(
                SubMenu {
                    label: t("Пауза", "Pause").into(),
                    submenu: vec![
                        item(t("30 минут", "30 minutes"), Cmd::Pause(Some(30))),
                        item(t("1 час", "1 hour"), Cmd::Pause(Some(60))),
                        item(t("2 часа", "2 hours"), Cmd::Pause(Some(120))),
                        item(t("До возобновления", "Until resumed"), Cmd::Pause(None)),
                    ],
                    ..Default::default()
                }
                .into(),
            ),
        }
        menu.extend([
            MenuItem::Separator,
            item(t("Настройки…", "Settings…"), Cmd::Settings),
            item(t("Выход", "Quit"), Cmd::Quit),
        ]);
        menu
    }

    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        eprintln!("matrixclock: трей недоступен ({reason:?}) — значок появится, когда он запустится");
        true
    }
}

/// Значок в трее. Ошибка — не повод останавливать демон: он работает и без значка.
/// Трей может запуститься позже демона (автозапуск) — значок тогда появится сам.
pub fn spawn(tray: Tray) -> Option<ksni::blocking::Handle<Tray>> {
    use ksni::blocking::TrayMethods;
    tray.assume_sni_available(true)
        .spawn()
        .map_err(|e| eprintln!("matrixclock: значок в трее недоступен: {e}"))
        .ok()
}

/// Значок нескольких размеров в формате SNI: ARGB32, порядок байт сетевой.
fn pixmaps(color: Rgb) -> Vec<ksni::Icon> {
    [22, 32, 48, 64]
        .into_iter()
        .map(|n| {
            let mut data = icon_rgba(n, color);
            data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.rotate_right(1)); // RGBA → ARGB
            ksni::Icon { width: n as i32, height: n as i32, data }
        })
        .collect()
}

/// Значок n×n в RGBA (без премультипликации): тёмная скруглённая плашка
/// и знак катаканы «ﾏ» цвета `color` (встроенный шрифт).
pub fn icon_rgba(n: usize, color: Rgb) -> Vec<u8> {
    let font = fontdue::Font::from_bytes(crate::gfx::BUILTIN_FONT, fontdue::FontSettings::default()).expect("встроенный шрифт");
    let (m, cov) = font.rasterize('ﾏ', n as f32 * 0.9);
    let (ox, oy) = ((n as i32 - m.width as i32) / 2, (n as i32 - m.height as i32) / 2);
    let (half, r) = (n as f32 / 2.0, n as f32 / 5.0);
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            // скруглённый квадрат: расстояние от центра пикселя до внутреннего прямоугольника
            let d = |v: usize| ((v as f32 + 0.5 - half).abs() - (half - r)).max(0.0);
            let alpha = (r - d(x).hypot(d(y)) + 0.5).clamp(0.0, 1.0);
            let (gx, gy) = (x as i32 - ox, y as i32 - oy);
            let inside = gx >= 0 && gy >= 0 && (gx as usize) < m.width && (gy as usize) < m.height;
            let g = if inside { cov[gy as usize * m.width + gx as usize] as f32 / 255.0 } else { 0.0 };
            let mix = |c: u8, bg: f32| (bg * (1.0 - g) + c as f32 * g) as u8;
            out[(y * n + x) * 4..][..4].copy_from_slice(&[mix(color.0, 8.0), mix(color.1, 16.0), mix(color.2, 10.0), (alpha * 255.0) as u8]);
        }
    }
    out
}

/// Местное время через `minutes` минут, "ЧЧ:ММ".
pub fn time_in(minutes: u32) -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut()) + minutes as libc::time_t * 60;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_glyph() {
        let px = super::icon_rgba(32, (0, 255, 0));
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "угол прозрачный");
        assert!(px.chunks(4).any(|p| p[1] > 200), "знак нарисован");
    }
}
