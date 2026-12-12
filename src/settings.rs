//! Окно настроек (--settings, eframe/egui): все параметры config.toml по вкладкам,
//! просмотр заставки с несохранёнными настройками, сохранение только изменённых
//! ключей с комментариями (config::save).

use crate::config::{self, Config, DigitStyle, Direction, Flow, Language, Mode, parse_color};
use eframe::egui::{self, Button, ComboBox, Ui, emath::Numeric};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Clock,
    Digits,
    Rain,
    Colors,
    Graphics,
    Console,
    Lock,
}

struct App {
    /// Как в файле (после последнего сохранения).
    old: Config,
    cfg: Config,
    /// Файл недоступен для записи — сохранится копия в ~/.config.
    read_only: bool,
    ru: bool,
    tab: Tab,
    status: Result<String, String>,
    /// Запущенный просмотр и его временный конфиг.
    preview: Option<(Child, PathBuf)>,
}

fn read_only(p: &Option<PathBuf>) -> bool {
    p.as_ref().is_some_and(|p| std::fs::OpenOptions::new().append(true).open(p).is_err())
}

pub fn run(cfg: Config) -> Result<(), String> {
    let ru = crate::info::resolve(cfg.general.language) == Language::Ru;
    let color = parse_color(&cfg.colors.color).unwrap_or((0, 0xff, 0x41));
    let icon = egui::IconData { rgba: crate::tray::icon_rgba(64, color), width: 64, height: 64 };
    let viewport = egui::ViewportBuilder::default()
        .with_title(if ru { "MatrixClock — настройки" } else { "MatrixClock settings" })
        .with_app_id("matrixclock")
        .with_inner_size([640.0, 620.0])
        .with_min_inner_size([480.0, 360.0])
        .with_icon(icon);
    let opts = eframe::NativeOptions { viewport, ..Default::default() };
    let app = App { read_only: read_only(&cfg.path), old: cfg.clone(), cfg, ru, tab: Tab::General, status: Ok(String::new()), preview: None };
    eframe::run_native("matrixclock", opts, Box::new(|_| Ok(Box::new(app)))).map_err(|e| format!("окно настроек: {e}"))
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some((_, p)) = &self.preview {
            let _ = std::fs::remove_file(p);
        }
    }
}

// ─────────────────────────────── строки таблицы ───────────────────────────────

fn row(ui: &mut Ui, label: &str, hint: &str, add: impl FnOnce(&mut Ui)) {
    let l = ui.label(label);
    if !hint.is_empty() {
        l.on_hover_text(hint);
    }
    add(ui);
    ui.end_row();
}

/// Ползунок; шаг дробных — сотая доля порядка диапазона, большие диапазоны — логарифмически.
fn num<T: Numeric>(ui: &mut Ui, label: &str, hint: &str, v: &mut T, r: RangeInclusive<T>) {
    let (lo, hi) = (r.start().to_f64(), r.end().to_f64());
    let mut s = egui::Slider::new(v, r).logarithmic(lo > 0.0 && hi / lo >= 100.0);
    if !T::INTEGRAL {
        s = s.step_by(10f64.powf((hi - lo).log10().floor() - 2.0));
    }
    row(ui, label, hint, |ui| {
        ui.add(s);
    });
}

fn check(ui: &mut Ui, label: &str, hint: &str, v: &mut bool) {
    row(ui, label, hint, |ui| {
        ui.checkbox(v, "");
    });
}

fn text(ui: &mut Ui, label: &str, hint: &str, v: &mut String) {
    row(ui, label, hint, |ui| {
        ui.text_edit_singleline(v);
    });
}

fn choice<T: PartialEq + Copy>(ui: &mut Ui, label: &str, hint: &str, v: &mut T, opts: &[(T, &str)]) {
    let current = opts.iter().find(|o| o.0 == *v).map_or("", |o| o.1);
    row(ui, label, hint, |ui| {
        ComboBox::from_id_salt(label).selected_text(current).show_ui(ui, |ui| {
            for &(o, name) in opts {
                ui.selectable_value(v, o, name);
            }
        });
    });
}

/// Цвет "#rrggbb".
fn color(ui: &mut Ui, label: &str, hint: &str, v: &mut String) {
    let mut c = parse_color(v).map_or([0; 3], |(r, g, b)| [r, g, b]);
    row(ui, label, hint, |ui| {
        if ui.color_edit_button_srgb(&mut c).changed() {
            *v = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        }
    });
}

// ─────────────────────────────────── окно ───────────────────────────────────

impl App {
    fn t(&self, ru: &'static str, en: &'static str) -> &'static str {
        if self.ru { ru } else { en }
    }

    fn fields(&mut self, ui: &mut Ui) {
        let ru = self.ru;
        let t = |a: &'static str, b: &'static str| if ru { a } else { b };
        let c = &mut self.cfg;
        match self.tab {
            Tab::General => {
                num(ui, t("Заставка через, мин простоя", "Start after, idle minutes"), "", &mut c.general.idle_minutes, 1..=1440);
                choice(ui, t("Язык даты и погоды", "Date and weather language"), "", &mut c.general.language, &[
                    (Language::Auto, t("по локали системы", "system locale")),
                    (Language::Ru, "Русский"),
                    (Language::En, "English"),
                    (Language::De, "Deutsch"),
                    (Language::Fr, "Français"),
                ]);
                text(ui, t("Место для погоды", "Weather location"), t("Город, можно уточнить: «Париж, Техас». Пусто — по IP", "City, may be qualified: \"Paris, Texas\". Empty — by IP"), &mut c.weather.location);
                choice(ui, t("Текстовый режим", "Text mode"), t("Отрисовка в терминале; графика в X выбирается сама", "Terminal rendering; X graphics is chosen automatically"), &mut c.general.mode, &[
                    (Mode::Auto, t("авто (голая консоль — 16 цветов)", "auto (bare console — 16 colors)")),
                    (Mode::Full, t("24-битный цвет", "24-bit color")),
                    (Mode::Lite, t("16 цветов, ASCII", "16 colors, ASCII")),
                ]);
            }
            Tab::Clock => {
                choice(ui, t("Формат", "Format"), "", &mut c.clock.hours, &[(24, t("24 часа", "24 hours")), (12, t("12 часов", "12 hours"))]);
                check(ui, t("Секунды", "Seconds"), "", &mut c.clock.seconds);
                check(ui, t("Мигать двоеточием", "Blink colon"), "", &mut c.clock.blink_colon);
                num(ui, t("Ширина, доля экрана", "Width, screen fraction"), "", &mut c.clock.size, 0.1..=1.0);
                num(ui, t("Высота не более, доля экрана", "Max height, screen fraction"), "", &mut c.clock.max_height, 0.1..=1.0);
                num(ui, t("Положение по горизонтали", "Horizontal position"), t("0 — левый край, 1 — правый", "0 — left edge, 1 — right"), &mut c.clock.position_x, 0.0..=1.0);
                num(ui, t("Положение по вертикали", "Vertical position"), t("0 — верх, 1 — низ", "0 — top, 1 — bottom"), &mut c.clock.position_y, 0.0..=1.0);
                num(ui, t("Толщина линий", "Line thickness"), "", &mut c.clock.thickness, 0.5..=2.0);
                num(ui, t("Расстояние между цифрами", "Digit spacing"), "", &mut c.clock.spacing, 0.0..=3.0);
            }
            Tab::Digits => {
                choice(ui, t("Рисунок цифр", "Digit style"), "", &mut c.digits.style, &[
                    (DigitStyle::Round, t("округлые", "round")),
                    (DigitStyle::Angular, t("угловатые", "angular")),
                ]);
                num(ui, t("Глубина объёма, символов", "Depth, characters"), "", &mut c.digits.depth, 0..=10);
                choice(ui, t("Направление объёма", "Depth direction"), "", &mut c.digits.depth_direction, &[
                    (Direction::DownRight, t("вниз-вправо", "down-right")),
                    (Direction::DownLeft, t("вниз-влево", "down-left")),
                    (Direction::UpRight, t("вверх-вправо", "up-right")),
                    (Direction::UpLeft, t("вверх-влево", "up-left")),
                    (Direction::Down, t("вниз", "down")),
                ]);
                num(ui, t("Радиус свечения", "Glow radius"), "", &mut c.digits.glow, 0..=10);
                num(ui, t("Сила свечения", "Glow strength"), "", &mut c.digits.glow_strength, 0.0..=1.0);
                num(ui, t("Заполнение символами", "Fill"), t("0 — пустые «стеклянные», 1 — сплошь символы", "0 — empty glass, 1 — solid characters"), &mut c.digits.fill, 0.0..=1.0);
                num(ui, t("Яркость символов внутри", "Inner brightness"), "", &mut c.digits.brightness, 0.1..=1.0);
                num(ui, t("Яркость кромки", "Rim brightness"), "", &mut c.digits.rim, 0.0..=1.0);
                choice(ui, t("Дождь и цифры", "Rain and digits"), "", &mut c.digits.flow, &[
                    (Flow::Through, t("сквозь", "through")),
                    (Flow::Around, t("обтекание", "around")),
                    (Flow::Splash, t("брызги и капли", "splash and drips")),
                    (Flow::Occlude, t("позади цифр", "behind digits")),
                ]);
                num(ui, t("Капли с кромок", "Drip rate"), t("Только для «брызги и капли»", "Only for \"splash and drips\""), &mut c.digits.drip_rate, 0.0..=10.0);
            }
            Tab::Rain => {
                num(ui, t("Плотность", "Density"), t("Струй на колонку: 0.2 — редкий, 1.5 — ливень", "Streams per column: 0.2 — sparse, 1.5 — downpour"), &mut c.rain.density, 0.0..=5.0);
                num(ui, t("Скорость, символов/с", "Speed, characters/s"), "", &mut c.rain.speed, 1.0..=200.0);
                num(ui, t("Разброс скорости", "Speed spread"), "", &mut c.rain.speed_spread, 0.0..=0.9);
                num(ui, t("Длина хвоста, символов", "Tail length, characters"), "", &mut c.rain.length, 1..=200);
                num(ui, t("Разброс длины", "Length spread"), "", &mut c.rain.length_spread, 0.0..=0.9);
                num(ui, t("Яркость", "Brightness"), "", &mut c.rain.brightness, 0.1..=1.0);
                num(ui, t("Мерцание, % символов в секунду", "Flicker, % characters per second"), "", &mut c.rain.flicker, 0.0..=100.0);
                let presets = [
                    ("matrix", t("катакана и цифры", "katakana and digits")),
                    ("ascii", t("латиница, цифры, знаки", "Latin, digits, signs")),
                    ("digits", t("цифры", "digits")),
                    ("binary", "0 1"),
                ];
                let charset = &mut c.rain.charset;
                let current = presets.iter().find(|p| p.0 == charset).map_or(t("свои символы", "custom"), |p| p.1);
                row(ui, t("Символы", "Characters"), t("Набор или свои символы, например 01ABCDEF", "A preset or your own characters, e.g. 01ABCDEF"), |ui| {
                    ui.horizontal(|ui| {
                        ComboBox::from_id_salt("charset").selected_text(current).show_ui(ui, |ui| {
                            for (v, name) in presets {
                                if ui.selectable_label(charset == v, name).clicked() {
                                    *charset = v.into();
                                }
                            }
                        });
                        ui.text_edit_singleline(charset);
                    });
                });
            }
            Tab::Colors => {
                color(ui, t("Дождь и цифры", "Rain and digits"), "", &mut c.colors.color);
                color(ui, t("Головы струй", "Stream heads"), "", &mut c.colors.head_color);
                color(ui, t("Фон", "Background"), "", &mut c.colors.background);
                color(ui, t("Тревога", "Alarm"), t("С каждым неверным паролем гамма сдвигается к этому цвету", "Each wrong password shifts the colors towards it"), &mut c.colors.alarm_color);
            }
            Tab::Graphics => {
                num(ui, t("Кадров в секунду", "Frames per second"), "", &mut c.graphics.fps, 1..=144);
                text(ui, t("Шрифт дождя (.ttf/.otf)", "Rain font (.ttf/.otf)"), t("Путь к файлу; пусто — встроенный", "File path; empty — built-in"), &mut c.graphics.font);
                num(ui, t("Высота символа, пикселей", "Glyph height, pixels"), "", &mut c.graphics.glyph_size, 8..=96);
                check(ui, t("Зеркальные символы", "Mirrored glyphs"), "", &mut c.graphics.mirror_glyphs);
                check(ui, t("Иконки непрочитанных", "Unread message icons"), t("Значки мессенджеров видны и на экране блокировки", "Messenger icons are also visible on the lock screen"), &mut c.graphics.unread_icons);
                num(ui, t("Слои дождя по глубине", "Rain depth layers"), "", &mut c.graphics.layers, 1..=4);
                num(ui, t("Скругление граней", "Bevel"), "", &mut c.graphics.bevel, 0.1..=1.0);
                num(ui, t("Блики", "Specular"), "", &mut c.graphics.specular, 0.0..=1.0);
                num(ui, t("Свечение (bloom)", "Bloom"), "", &mut c.graphics.bloom, 0.0..=3.0);
                num(ui, t("Экспозиция", "Exposure"), "", &mut c.graphics.exposure, 0.2..=4.0);
                num(ui, t("Затемнение углов", "Vignette"), "", &mut c.graphics.vignette, 0.0..=1.0);
                num(ui, t("Отражение пола", "Floor reflection"), t("0 — нет пола", "0 — no floor"), &mut c.graphics.reflection, 0.0..=1.0);
                num(ui, t("Высота пола, доля экрана", "Floor height, screen fraction"), "", &mut c.graphics.floor_height, 0.05..=0.5);
            }
            Tab::Console => {
                num(ui, t("Кадров в секунду", "Frames per second"), t("В голой консоли не завышайте", "Keep it low on a bare console"), &mut c.console.fps, 1..=60);
                num(ui, t("Высота знакоместа к ширине", "Cell height to width"), t("«0» вытянут по вертикали — уменьшите", "\"0\" too tall — decrease"), &mut c.console.cell_aspect, 1.0..=4.0);
                text(ui, t("Шрифт голой консоли", "Bare console font"), t("Имя из /usr/share/kbd/consolefonts без расширения; пусто — не менять", "Name from /usr/share/kbd/consolefonts without extension; empty — keep"), &mut c.console.font);
            }
            Tab::Lock => {
                check(ui, t("Требовать пароль", "Require password"), t("Выключено — просто заставка, выход по любой клавише", "Off — just a screensaver, any key exits"), &mut c.lock.enabled);
                text(ui, t("Надпись поля пароля", "Password prompt"), "", &mut c.lock.prompt);
                num(ui, t("Ожидание ввода, с", "Input timeout, s"), "", &mut c.lock.input_timeout, 1..=600);
                num(ui, t("Неверных паролей до паузы", "Wrong passwords before lockout"), "", &mut c.lock.max_attempts, 1..=100);
                num(ui, t("Пауза после них, с", "Lockout, s"), "", &mut c.lock.lockout_seconds, 0..=3600);
                check(ui, t("Запрет переключения консолей", "Lock all consoles"), t("Голая консоль: как vlock -a, нужны права", "Bare console: like vlock -a, needs privileges"), &mut c.lock.lock_all_vt);
                text(ui, t("Сервис PAM", "PAM service"), "/etc/pam.d/<имя>", &mut c.lock.pam_service);
            }
        }
    }

    fn save(&mut self) {
        match config::save(&self.old, &self.cfg) {
            Ok(p) => {
                self.status = Ok(format!("{} {}", self.t("Сохранено:", "Saved:"), p.display()));
                self.cfg.path = Some(p);
                self.old = self.cfg.clone();
                self.read_only = false;
            }
            Err(e) => self.status = Err(e),
        }
    }

    /// Заставка с текущими (в том числе несохранёнными) настройками, без пароля.
    fn preview(&mut self) -> Result<(), String> {
        self.cfg.validate()?;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = dir.join(format!("matrixclock-preview-{}.toml", std::process::id()));
        let text = toml::to_string(&self.cfg).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let child = Command::new(&exe).arg("--no-lock").arg("--config").arg(&path).spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        self.preview = Some((child, path));
        Ok(())
    }

    fn actions(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        let file = match &self.cfg.path {
            Some(p) => p.display().to_string(),
            None => self.t("нет — будет создан ~/.config/matrixclock/config.toml", "none — ~/.config/matrixclock/config.toml will be created").into(),
        };
        let ro = if self.read_only { self.t(" (только чтение — сохранится копия в ~/.config)", " (read-only — a copy is saved to ~/.config)") } else { "" };
        ui.label(format!("{} {file}{ro}", self.t("Файл:", "File:")));
        match &self.status {
            Ok(s) => ui.label(s),
            Err(e) => ui.colored_label(ui.visuals().error_fg_color, e),
        };
        ui.horizontal(|ui| {
            let changed = self.cfg != self.old;
            if ui.add_enabled(changed, Button::new(self.t("Сохранить", "Save"))).clicked() {
                self.save();
            }
            if ui.add_enabled(changed, Button::new(self.t("Отменить изменения", "Revert"))).clicked() {
                self.cfg = self.old.clone();
                self.status = Ok(String::new());
            }
            let hint = self.t("Заставка с этими настройками, без пароля. Выход — клавиша или мышь", "Screensaver with these settings, no password. Any key or mouse exits");
            if ui.add_enabled(self.preview.is_none(), Button::new(self.t("Просмотр", "Preview"))).on_hover_text(hint).clicked()
                && let Err(e) = self.preview()
            {
                self.status = Err(e);
            }
            if ui.button(self.t("Закрыть", "Close")).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
        ui.add_space(6.0);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if let Some((c, p)) = &mut self.preview {
            if matches!(c.try_wait(), Ok(None)) {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            } else {
                let _ = std::fs::remove_file(p);
                self.preview = None;
            }
        }
        let tabs = [
            (Tab::General, self.t("Общие", "General")),
            (Tab::Clock, self.t("Часы", "Clock")),
            (Tab::Digits, self.t("Цифры", "Digits")),
            (Tab::Rain, self.t("Дождь", "Rain")),
            (Tab::Colors, self.t("Цвета", "Colors")),
            (Tab::Graphics, self.t("Графика", "Graphics")),
            (Tab::Console, self.t("Консоль", "Console")),
            (Tab::Lock, self.t("Блокировка", "Lock")),
        ];
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (tab, name) in tabs {
                    ui.selectable_value(&mut self.tab, tab, name);
                }
            });
            ui.add_space(4.0);
        });
        egui::Panel::bottom("actions").show(ui, |ui| self.actions(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            ui.spacing_mut().slider_width = 260.0;
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("fields").num_columns(2).spacing([24.0, 10.0]).striped(true).show(ui, |ui| self.fields(ui));
            });
        });
    }
}
