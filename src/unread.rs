//! Значки мессенджеров из StatusNotifierItem. Читаем состояние самих
//! приложений, а не историю всплывающих уведомлений.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy, connection, proxy};
use zbus::proxy::CacheProperties;

const NAMESPACES: [&str; 2] = ["org.kde", "org.freedesktop"];
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
type ToolTip = (String, Pixmaps, String, String);

#[derive(Clone, PartialEq, Eq)]
pub struct Icon {
    pub w: i32,
    pub h: i32,
    pub rgba: Vec<u8>,
}

type Pending = Mutex<Option<Vec<Icon>>>;

/// D-Bus не должен задерживать кадр или ввод пароля. Опрос нужен только
/// пока заставка на экране; рендерер получает лишь изменившийся снимок.
pub fn start() -> Arc<Pending> {
    let pending = Arc::new(Mutex::new(None));
    let weak = Arc::downgrade(&pending);
    std::thread::spawn(move || {
        let Ok(bus) = connection::Builder::session()
            .and_then(|b| b.method_timeout(Duration::from_millis(500)).build()) else { return };
        let mut last = Vec::new();
        while let Some(pending) = weak.upgrade() {
            let icons = snapshot(&bus);
            if icons != last {
                if let Ok(mut pending) = pending.lock() {
                    *pending = Some(icons.clone());
                }
                last = icons;
            }
            drop(pending);
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    pending
}

fn props<'a>(bus: &Connection, dest: &'a str, path: &'a str, iface: &'a str) -> zbus::Result<Proxy<'a>> {
    proxy::Builder::new(bus)
        .destination(dest)?
        .path(path)?
        .interface(iface)?
        .cache_properties(CacheProperties::No)
        .build()
}

fn endpoint(item: &str) -> (&str, &str) {
    // Одни реализации возвращают имя сервиса, другие — имя и путь объекта.
    item.find('/').map_or((item, "/StatusNotifierItem"), |i| item.split_at(i))
}

#[derive(Clone, Copy)]
enum Messenger {
    Telegram = 0,
    Whatsie = 1,
}

impl Messenger {
    fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "telegramdesktop" | "org.telegram.desktop" => Some(Self::Telegram),
            "whatsie" | "com.ktechpit.whatsie" => Some(Self::Whatsie),
            _ => None,
        }
    }

    fn unread(self, title: &str) -> bool {
        let count = match self {
            // Telegram Desktop: TrayIconToolTip(), один и тот же формат во всех локалях.
            Self::Telegram => title.strip_prefix("Telegram Desktop (").and_then(|s| s.strip_suffix(')')),
            // Whatsie: "Whatsie — %n unread [— Do not disturb ...]". Число идёт
            // первым во всех переводах. Время в подсказке для DND (HH:mm) не счётчик.
            Self::Whatsie => title.strip_prefix("Whatsie — ")
                .and_then(|s| s.split_once(' ')).map(|(n, _)| n),
        };
        count.and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n > 0)
    }
}

fn snapshot(bus: &Connection) -> Vec<Icon> {
    let mut icons = [None, None];
    for ns in NAMESPACES {
        let watcher = format!("{ns}.StatusNotifierWatcher");
        let Ok(watcher) = props(bus, &watcher, "/StatusNotifierWatcher", &watcher) else { continue };
        let Ok(items) = watcher.get_property::<Vec<String>>("RegisteredStatusNotifierItems") else { continue };
        for item in items {
            let (dest, path) = endpoint(&item);
            for iface_ns in NAMESPACES {
                let iface = format!("{iface_ns}.StatusNotifierItem");
                let Ok(p) = props(bus, dest, path, &iface) else { continue };
                let Ok(id) = p.get_property::<String>("Id") else { continue };
                if let Some(app) = Messenger::from_id(&id)
                    && icons[app as usize].is_none()
                    && let Ok((_, _, title, _)) = p.get_property::<ToolTip>("ToolTip")
                    && app.unread(&title)
                    && let Ok(pixmaps) = p.get_property::<Pixmaps>("IconPixmap")
                {
                    icons[app as usize] = pixmap(pixmaps);
                }
                break;
            }
        }
    }
    icons.into_iter().flatten().collect()
}

fn pixmap(pixmaps: Pixmaps) -> Option<Icon> {
    let (w, h, mut rgba) = pixmaps.into_iter()
        .filter(|(w, h, argb)| (1..=256).contains(w) && (1..=256).contains(h) && argb.len() == (w * h * 4) as usize)
        .min_by_key(|(w, h, _)| (*w.max(h) - 48).abs())?;
    // StatusNotifierItem передаёт ARGB в сетевом порядке; OpenGL ждёт RGBA.
    for px in rgba.as_chunks_mut::<4>().0 {
        px.rotate_left(1);
    }
    Some(Icon { w, h, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_requires_the_messengers_counter() {
        use Messenger::*;
        assert!(Telegram.unread("Telegram Desktop (23)"));
        assert!(!Telegram.unread("Telegram Desktop"));
        assert!(!Telegram.unread("Telegram Desktop (0)"));
        assert!(!Telegram.unread("Incoming call (1)"));
        assert!(Whatsie.unread("Whatsie — 3 непрочитанных — Не беспокоить до 19:30"));
        assert!(!Whatsie.unread("Whatsie — Do not disturb until 19:30"));
        assert!(!Whatsie.unread("Whatsie"));
        assert!(Messenger::from_id("random-app").is_none());
    }

    #[test]
    fn watcher_addresses() {
        assert_eq!(endpoint("org.example.Client"), ("org.example.Client", "/StatusNotifierItem"));
        assert_eq!(endpoint(":1.2/org/example/Tray"), (":1.2", "/org/example/Tray"));
    }

    #[test]
    fn validates_and_converts_argb() {
        let icon = pixmap(vec![(0, 1, vec![]), (48, 48, vec![0]), (1, 1, vec![4, 1, 2, 3])]).unwrap();
        assert_eq!((icon.w, icon.h, icon.rgba), (1, 1, vec![1, 2, 3, 4]));
        assert!(pixmap(vec![(i32::MAX, i32::MAX, vec![])]).is_none());
    }
}
