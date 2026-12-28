//! The window: disks on the left, everything about the chosen one on the right.
use crate::bench::{self, Speeds, Stop, Test};
use crate::model::{Bus, Disk, Verdict, hours, number, size};
use crate::store::{self, Record, Settings};
use crate::theme::*;
use crate::{demo, disk};
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

pub const SIZE: [f32; 2] = [880.0, 640.0];
const LIST: f32 = 250.0;
const GREEN: Color32 = Color32::from_rgb(120, 178, 110);
const AMBER: Color32 = Color32::from_rgb(222, 160, 72);

pub enum Start {
    Disk(usize),
    Settings,
}

/// A speed check on its way.
struct Running {
    /// `Disk::key`.
    disk: String,
    test: Test,
    share: f32,
    speeds: Speeds,
}

#[derive(Default)]
struct State {
    disks: Vec<Disk>,
    reading: bool,
    running: Option<Running>,
    /// Disk key and what went wrong with its check.
    trouble: Option<(String, String)>,
    history: Vec<Record>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    cancel: AtomicBool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct App {
    demo: bool,
    /// None: nothing is saved.
    dir: Option<PathBuf>,
    shared: Arc<Shared>,
    check: Option<JoinHandle<()>>,
    chosen: usize,
    letter: Option<char>,
    details: bool,
    in_settings: bool,
    confirm: bool,
    /// The first click on "clear history" only asks.
    wipe: bool,
    settings: Settings,
    saved: Settings,
    art: Art,
}

impl Drop for App {
    /// The check must close and so delete its file before the program is gone.
    fn drop(&mut self) {
        self.shared.cancel.store(true, Relaxed);
        if let Some(t) = self.check.take() {
            let _ = t.join();
        }
    }
}

impl App {
    pub fn new(ctx: &egui::Context, demo: bool, start: Start) -> Self {
        setup_style(ctx);
        let dir = if demo { None } else { store::data_dir() };
        let settings = dir.as_deref().map(Settings::load).unwrap_or_default();
        let mut app = Self {
            demo,
            shared: Arc::default(),
            check: None,
            chosen: if let Start::Disk(n) = start { n } else { 0 },
            letter: None,
            details: false,
            in_settings: matches!(start, Start::Settings),
            confirm: false,
            wipe: false,
            saved: settings.clone(),
            settings,
            art: Art::new(ctx),
            dir,
        };
        app.shared.state().history = if demo { demo::history() } else { app.dir.as_deref().map(store::history).unwrap_or_default() };
        app.read(ctx, true);
        app
    }

    /// Reads all disks in the background. `first`: also removes files left after a power cut.
    fn read(&mut self, ctx: &egui::Context, first: bool) {
        if self.demo {
            self.shared.state().disks = demo::disks();
            return;
        }
        if std::mem::replace(&mut self.shared.state().reading, true) {
            return;
        }
        let (shared, ctx) = (self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let disks = disk::scan();
            let letters: Vec<char> = disks.iter().flat_map(|d| d.letters.clone()).collect();
            {
                let mut s = shared.state();
                s.disks = disks;
                s.reading = false;
            }
            ctx.request_repaint();
            if first {
                letters.iter().for_each(|l| bench::clean(format!("{l}:\\").as_ref()));
            }
        });
    }

    fn start(&mut self, ctx: &egui::Context, d: &Disk, letter: char) {
        // The previous check has ended, see the button.
        if let Some(t) = self.check.take() {
            let _ = t.join();
        }
        self.shared.cancel.store(false, Relaxed);
        {
            let mut s = self.shared.state();
            s.trouble = None;
            s.running = Some(Running { disk: d.key.clone(), test: Test::Fill, share: 0.0, speeds: Speeds::default() });
        }
        let (shared, ctx, key, dir, demo) = (self.shared.clone(), ctx.clone(), d.key.clone(), self.dir.clone(), self.demo);
        self.check = Some(std::thread::spawn(move || {
            let tell = |test, share, speeds: &Speeds| {
                shared.state().running = Some(Running { disk: key.clone(), test, share, speeds: *speeds });
                ctx.request_repaint();
            };
            let cable = |list: &[Disk]| list.iter().find(|d| d.key == key).and_then(|d| d.health.as_ref()?.cable);
            let before = if demo { None } else { cable(&disk::scan()) };
            // A crash inside must not leave the window waiting forever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if demo { pretend(&shared.cancel, tell) } else { bench::run(format!("{letter}:\\").as_ref(), &shared.cancel, tell) }
            }))
            .unwrap_or(Err(Stop::Failed("Внутренняя ошибка программы".into())));
            let fresh = if demo { None } else { Some(disk::scan()) };
            // Load is the best moment to catch a bad cable.
            let grown = before.zip(fresh.as_deref().and_then(cable)).map_or(0, |(a, b)| b.saturating_sub(a));
            let mut s = shared.state();
            s.running = None;
            if grown > 0 {
                s.trouble = Some((key.clone(), format!("Во время проверки добавилось сбоев связи: {}. Замени кабель SATA или попробуй другой порт.", number(grown))));
            }
            if let Some(d) = fresh {
                s.disks = d;
            }
            match result {
                Ok(speeds) => {
                    store::add(&mut s.history, Record { disk: key.clone(), when: store::now(), letter, speeds });
                    if let Some(dir) = &dir {
                        store::save_history(dir, &s.history);
                    }
                }
                Err(Stop::Cancelled) => {}
                Err(Stop::Failed(e)) => s.trouble = Some((key.clone(), e)),
            }
            drop(s);
            ctx.request_repaint();
        }));
    }

    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let bar = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 34.0));
        if ui.interact(bar, ui.scope_id().with("title"), egui::Sense::drag()).drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let (reading, running) = {
            let s = self.shared.state();
            (s.reading, s.running.is_some())
        };
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.art.logo).fit_to_exact_size(egui::vec2(30.0, 30.0)));
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(8.0);
            ui.label(mono("hlrn_", 21.0, RED));
            ui.label(mono("disk", 21.0, TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if close_button(ui) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if minimize_button(ui) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                ui.add_space(6.0);
                if ui.selectable_label(self.in_settings, "Настройки").clicked() {
                    self.in_settings = !self.in_settings;
                }
                ui.add_space(4.0);
                if ui.add_enabled(!reading && !running, egui::Button::new("Обновить")).on_hover_text("Прочитать диски ещё раз").clicked() {
                    self.read(&ui.ctx().clone(), false);
                }
                if reading {
                    ui.add_space(8.0);
                    ui.spinner();
                }
            });
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let shared = self.shared.clone();
        let s = shared.state();
        for (i, d) in s.disks.iter().enumerate() {
            let (verdict, _) = d.verdict();
            let here = i == self.chosen && !self.in_settings;
            let r = ui.scope_builder(egui::UiBuilder::new().id_salt(&d.key).sense(egui::Sense::click()), |ui| {
                let hover = ui.response().hovered();
                let (fill, edge) = if here { (BLOOD.gamma_multiply(0.45), RED.gamma_multiply(0.7)) } else { (veil(if hover { 22 } else { 10 }), veil(26)) };
                egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0, edge)).corner_radius(2).inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(egui::Label::new(bold(d.name.as_str(), 14.5)).truncate());
                    ui.label(RichText::new(place(d)).size(12.5).color(DIM));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        lamp(ui, color(verdict));
                        ui.label(RichText::new(verdict.text()).size(13.0).color(color(verdict)));
                        if let Some(t) = d.health.as_ref().and_then(|h| h.temp) {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(format!("{t} °C")).size(13.0)));
                        }
                    });
                });
            });
            if r.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                if self.chosen != i {
                    (self.letter, self.details) = (None, false);
                }
                (self.chosen, self.in_settings) = (i, false);
            }
        }
        if s.disks.is_empty() {
            ui.weak(if s.reading { "Читаю диски..." } else { "Диски не найдены" });
        }
    }

    fn disk_page(&mut self, ui: &mut egui::Ui) {
        let shared = self.shared.clone();
        let s = shared.state();
        // A disk may be gone after a refresh.
        self.chosen = self.chosen.min(s.disks.len().saturating_sub(1));
        let Some(d) = s.disks.get(self.chosen) else { return };
        let (verdict, why) = d.verdict();
        let tint = color(verdict);
        egui::Frame::new().fill(tint.gamma_multiply(0.10)).stroke(egui::Stroke::new(1.0, tint.gamma_multiply(0.55))).corner_radius(2).inner_margin(egui::Margin::symmetric(16, 11)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(bold(verdict.text(), 22.0).color(tint));
            for w in &why {
                ui.add(egui::Label::new(w).wrap());
            }
        });
        tiles(ui, d);
        if let Some(n) = d.note() {
            ui.add(egui::Label::new(RichText::new(n).size(13.0).color(AMBER)).wrap());
        }
        self.speed(ui, &s, d);
        let Some(h) = d.health.as_ref().filter(|h| !h.attrs.is_empty()) else { return };
        if ui.selectable_label(self.details, if self.details { "Скрыть подробности" } else { "Все данные SMART" }).clicked() {
            self.details = !self.details;
        }
        if self.details {
            card(ui, |ui| {
                let sata = h.attrs.iter().any(|a| a.score.is_some());
                egui::Grid::new("smart").num_columns(if sata { 5 } else { 2 }).striped(true).spacing([18.0, 5.0]).show(ui, |ui| {
                    let small = |t: &str| RichText::new(t).size(13.0);
                    if sata {
                        for t in ["№", "Что это", "Оценка", "Худшая", "Значение"] {
                            ui.label(small(t).color(DIM));
                        }
                        ui.end_row();
                    }
                    for a in &h.attrs {
                        if sata {
                            ui.label(small(&format!("{:02X}", a.id)).color(DIM));
                        }
                        ui.label(small(&a.name));
                        if let Some((now, worst)) = a.score {
                            ui.label(small(&now.to_string()));
                            ui.label(small(&worst.to_string()));
                        }
                        ui.label(small(&a.raw));
                        ui.end_row();
                    }
                });
                if sata {
                    ui.label(RichText::new("Оценку ставит сам диск: чем меньше, тем хуже.").size(12.5).color(DIM));
                }
            });
        }
    }

    fn speed(&mut self, ui: &mut egui::Ui, s: &State, d: &Disk) {
        let letter = self.letter.filter(|l| d.letters.contains(l)).or(d.letters.first().copied());
        let mine = s.running.as_ref().filter(|r| r.disk == d.key);
        let past: Vec<&Record> = s.history.iter().filter(|r| r.disk == d.key).rev().take(5).collect();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(bold("Скорость", 17.0));
                if let (None, Some(r)) = (mine, past.first()) {
                    ui.label(RichText::new(&r.when).size(12.5).color(DIM));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if mine.is_some() {
                        if ui.button("Отмена").clicked() {
                            self.shared.cancel.store(true, Relaxed);
                        }
                        return;
                    }
                    let r = ui.add_enabled(letter.is_some() && s.running.is_none() && !s.reading, main_button("Проверить"));
                    if r.on_disabled_hover_text(if letter.is_none() { "У диска нет буквы" } else { "Диски сейчас заняты программой" }).clicked() {
                        self.confirm = true;
                    }
                    if d.letters.len() > 1 {
                        for l in d.letters.iter().rev() {
                            if ui.selectable_label(Some(*l) == letter, format!("{l}:")).clicked() {
                                self.letter = Some(*l);
                            }
                        }
                    }
                });
            });
            if let Some(r) = mine {
                let step = Test::ALL.iter().position(|t| *t == r.test).unwrap_or(0) as f32;
                let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 5.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 1.0, veil(22));
                let done = (step + r.share) / Test::ALL.len() as f32;
                ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * done, bar.height())), 1.0, RED);
                ui.label(RichText::new(if self.shared.cancel.load(Relaxed) { "Останавливаю..." } else { r.test.name() }).size(13.0).color(DIM));
                table(ui, &r.speeds);
                return;
            }
            if let Some((_, e)) = s.trouble.as_ref().filter(|(k, _)| *k == d.key) {
                ui.add(egui::Label::new(RichText::new(e).color(RED)).wrap());
            }
            let Some(last) = past.first() else {
                ui.label(RichText::new("Ещё не проверял. Займёт около 20 секунд.").size(13.0).color(DIM));
                return;
            };
            table(ui, &last.speeds);
            for t in bench::explain(d, &last.speeds) {
                ui.add(egui::Label::new(RichText::new(t).size(13.5)).wrap());
            }
            if past.len() > 1 {
                ui.label(RichText::new("Раньше: большие файлы, чтение / запись").size(12.5).color(DIM));
                for r in &past[1..] {
                    ui.label(RichText::new(format!("{}   {} / {} МБ/с", r.when, fast(r.speeds.seq_read), fast(r.speeds.seq_write))).size(12.5).color(DIM));
                }
            }
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Плотность фона");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{}%", s.opacity));
                    ui.spacing_mut().slider_width = 180.0;
                    ui.add(egui::Slider::new(&mut s.opacity, 30..=100).show_value(false));
                });
            });
            ui.checkbox(&mut s.texture, "Потёртости на фоне");
        });
        card(ui, |ui| {
            if !self.wipe {
                self.wipe = ui.button("Очистить историю скорости").clicked();
            } else if ui.add(main_button("Точно очистить?")).clicked() {
                self.wipe = false;
                let mut st = self.shared.state();
                st.history.clear();
                if let Some(dir) = &self.dir {
                    store::save_history(dir, &st.history);
                }
            }
            if ui.button("Страница программы на GitHub").clicked() {
                open(env!("CARGO_PKG_REPOSITORY"));
            }
            ui.label(RichText::new(format!("hlrn_disk {}", env!("CARGO_PKG_VERSION"))).small().color(DIM));
        });
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        if !self.confirm {
            return;
        }
        let Some(d) = self.shared.state().disks.get(self.chosen).cloned() else {
            self.confirm = false;
            return;
        };
        let Some(letter) = self.letter.filter(|l| d.letters.contains(l)).or(d.letters.first().copied()) else {
            self.confirm = false;
            return;
        };
        let room = self.demo || bench::free(format!("{letter}:\\").as_ref()).is_some_and(bench::enough);
        egui::Window::new(format!("Проверить скорость {letter}:?")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(380.0);
            for (i, w) in bench::warnings(&d).into_iter().enumerate() {
                // The third one is about a disk in trouble; a plate disk has no second one.
                let grave = i == if d.hdd == Some(true) { 1 } else { 2 };
                ui.add(egui::Label::new(RichText::new(w).color(if grave { RED } else { TEXT })).wrap());
            }
            if !room {
                ui.colored_label(RED, "Мало места: нужно 1,6 ГБ свободных.");
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(room, main_button("Начать")).clicked() {
                    self.confirm = false;
                    self.start(&ui.ctx().clone(), &d, letter);
                }
                if ui.button("Не надо").clicked() {
                    self.confirm = false;
                }
            });
        });
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        // Saved once the mouse is released, not on every step of a slider.
        self.wipe &= self.in_settings;
        if self.settings != self.saved && !ui.input(|i| i.pointer.any_down()) {
            self.saved = self.settings.clone();
            if let Some(d) = &self.dir {
                self.settings.save(d);
            }
        }
        let ctx = ui.ctx().clone();
        let window = ui.max_rect();
        let p = ui.painter();
        p.rect_filled(window, 0.0, BLACK.gamma_multiply(self.settings.opacity as f32 / 100.0));
        if self.settings.texture {
            let uv = egui::Rect::from_min_size(egui::Pos2::ZERO, window.size() / 512.0);
            p.image(self.art.grunge.id(), window, uv, Color32::WHITE);
        }
        p.rect_stroke(window, 0.0, egui::Stroke::new(1.0, veil(46)), egui::StrokeKind::Inside);
        // Torn red line under the title, thinner towards the end.
        for (from, to, dy, w) in [(0.0, 0.34, 0.0, 2.0), (0.06, 0.52, 1.5, 1.2), (0.30, 0.78, 0.5, 0.7)] {
            let y = window.top() + 51.0 + dy;
            let x = |t: f32| window.left() + 16.0 + (window.width() - 32.0) * t;
            p.line_segment([egui::pos2(x(from), y), egui::pos2(x(to), y - 1.0)], egui::Stroke::new(w, Color32::from_rgb(150, 30, 30)));
        }
        let pad = |left, right, top| egui::Frame::new().inner_margin(egui::Margin { left, right, top, bottom: 10 });
        egui::Panel::top("header").frame(pad(16, 16, 10)).show_separator_line(false).show(ui, |ui| self.title_bar(ui));
        let asking = self.confirm;
        egui::Panel::left("disks").frame(pad(16, 6, 8)).exact_size(LIST).resizable(false).show_separator_line(false).show(ui, |ui| {
            ui.add_enabled_ui(!asking, |ui| egui::ScrollArea::vertical().id_salt("list").auto_shrink([false, false]).show(ui, |ui| self.list(ui)));
        });
        egui::CentralPanel::default().frame(pad(6, 16, 8)).show(ui, |ui| {
            ui.add_enabled_ui(!asking, |ui| {
                egui::ScrollArea::vertical().id_salt((self.in_settings, self.chosen)).auto_shrink([false, false]).show(ui, |ui| if self.in_settings { self.settings_page(ui) } else { self.disk_page(ui) });
            });
        });
        self.confirm_window(&ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            (self.confirm, self.in_settings) = (false, false);
        }
    }
}

/// The check in demo mode: numbers grow, nothing is touched.
fn pretend(cancel: &AtomicBool, mut tell: impl FnMut(Test, f32, &Speeds)) -> Result<Speeds, Stop> {
    let end = demo::speeds();
    let mut s = Speeds::default();
    for t in Test::ALL {
        for i in 0..10 {
            if cancel.load(Relaxed) {
                return Err(Stop::Cancelled);
            }
            tell(t, i as f32 / 10.0, &s);
            std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { 60 }));
        }
        match t {
            Test::Fill => {}
            Test::SeqRead => s.seq_read = end.seq_read,
            Test::ManyRead => s.many_read = end.many_read,
            Test::OneRead => s.one_read = end.one_read,
            Test::SeqWrite => s.seq_write = end.seq_write,
            Test::ManyWrite => s.many_write = end.many_write,
            Test::OneWrite => s.one_write = end.one_write,
        }
    }
    Ok(s)
}

fn color(v: Verdict) -> Color32 {
    match v {
        Verdict::Good => GREEN,
        Verdict::Watch => AMBER,
        Verdict::Bad => RED,
        Verdict::Unknown => DIM,
    }
}

/// "C: D: · 1 ТБ · NVMe SSD"
fn place(d: &Disk) -> String {
    let letters: Vec<String> = d.letters.iter().map(|l| format!("{l}:")).collect();
    let letters = if letters.is_empty() { "без буквы".into() } else { letters.join(" ") };
    format!("{letters} · {} · {}", size(d.size), d.kind())
}

fn lamp(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 6.0, c.gamma_multiply(0.22));
    ui.painter().circle_filled(r.center(), 3.5, c);
}

/// The main facts, three in a row.
fn tiles(ui: &mut egui::Ui, d: &Disk) {
    let h = d.health.clone().unwrap_or_default();
    let hot = h.temp.zip(h.hot).is_some_and(|(t, max)| t >= max);
    let worn = h.used.is_some_and(|u| u >= 90);
    // For SATA the sectors say more than the error counter, which is still named in the reasons.
    let sectors = [h.replaced, h.pending, h.lost].into_iter().flatten().reduce(|a, b| a.saturating_add(b));
    let faults = sectors.or(h.errors);
    let slow = d.link.is_some_and(|l| !l.full());
    let life = match (d.hdd, h.used) {
        (Some(true), None) => Some("нет".to_string()),
        (_, u) => u.map(|u| format!("{u}%")),
    };
    let power = [h.starts.map(|n| format!("Включений: {}", number(n))), h.power_cuts.map(|n| format!("Внезапных отключений: {}", number(n)))];
    let all: [(&str, Option<String>, bool, String); 6] = [
        ("Температура", h.temp.map(|t| format!("{t} °C")), hot, h.hot.map_or(String::new(), |t| format!("Горячо от {t} °C"))),
        ("Износ", life, worn, if d.hdd == Some(true) { "У жёстких дисков нет ресурса записи".into() } else { "Сколько паспортного ресурса записи уже ушло".into() }),
        ("Наработка", h.hours.map(hours), false, [h.hours.map(|n| format!("Часов: {}", number(n)))].into_iter().chain(power).flatten().collect::<Vec<_>>().join("\n")),
        ("Записано", h.written.map(size), false, h.read.map_or(String::new(), |n| format!("Прочитано: {}", size(n)))),
        (if d.bus == Bus::Nvme { "Ошибки данных" } else { "Плохие секторы" }, faults.map(number), faults.is_some_and(|n| n > 0), "Чем меньше, тем лучше. Главное, чтобы число не росло".into()),
        ("Подключение", d.link.map(|l| l.text()).or((d.bus == Bus::Usb).then(|| "USB".into())), slow, d.link.map_or(String::new(), |l| format!("Диск умеет {}", l.best()))),
    ];
    for row in all.chunks(3) {
        ui.columns(3, |c| {
            for (ui, (name, value, alarm, hint)) in c.iter_mut().zip(row) {
                let r = egui::Frame::new().fill(veil(10)).stroke(egui::Stroke::new(1.0, veil(26))).corner_radius(2).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(*name).size(12.5).color(DIM));
                    match value {
                        Some(v) => ui.label(bold(v, 18.0).color(if *alarm { AMBER } else { TEXT })),
                        None => ui.label(bold("не сообщает", 18.0).size(15.0).line_height(Some(ui.fonts_mut(|f| f.row_height(&egui::FontId::new(18.0, egui::FontFamily::Name("bold".into())))))) .color(DIM.gamma_multiply(0.7))),
                    };
                });
                if value.is_some() && !hint.is_empty() {
                    r.response.on_hover_text(hint);
                }
            }
        });
    }
}

fn fast(v: f64) -> String {
    if v < 100.0 { format!("{v:.1}").replace('.', ",") } else { number(v.round() as u64) }
}

/// Three kinds of work, reading and writing side by side.
fn table(ui: &mut egui::Ui, s: &Speeds) {
    let rows = [
        ("Большие файлы", "Копирование фильмов и игр", s.seq_read, s.seq_write),
        ("Много мелких сразу", "4 КБ, 32 запроса сразу. Здесь важен и процессор", s.many_read, s.many_write),
        ("Мелкие по одному", "4 КБ, по одному запросу. Так чаще всего работают Windows и программы", s.one_read, s.one_write),
    ];
    let cell = |ui: &mut egui::Ui, width: f32, add: &dyn Fn(&mut egui::Ui)| {
        ui.allocate_ui_with_layout(egui::vec2(width, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(width);
            add(ui);
        });
    };
    let head = |t: &str| RichText::new(t).size(12.5).color(DIM);
    ui.horizontal(|ui| {
        cell(ui, 210.0, &|_| {});
        cell(ui, 140.0, &|ui| _ = ui.label(head("Чтение, МБ/с")));
        cell(ui, 140.0, &|ui| _ = ui.label(head("Запись, МБ/с")));
    });
    for (name, hint, read, write) in rows {
        ui.horizontal(|ui| {
            cell(ui, 210.0, &|ui| _ = ui.label(name).on_hover_text(hint));
            for v in [read, write] {
                cell(ui, 140.0, &|ui| _ = if v > 0.0 { ui.label(bold(fast(v), 17.0)) } else { ui.label(head("...")) });
            }
        });
    }
}

fn main_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(BLOOD)
}

fn minimize_button(ui: &mut egui::Ui) -> bool {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(34.0, 28.0), egui::Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect, 2.0, veil(38));
    }
    let c = rect.center();
    ui.painter().line_segment([c - egui::vec2(5.0, 0.0), c + egui::vec2(5.0, 0.0)], egui::Stroke::new(1.3, TEXT));
    r.clicked()
}

fn open(target: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

pub fn show_error(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("hlrn_disk"), MB_ICONERROR);
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Drawn only when something changes: an idle window costs nothing.
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape, vec2};

    fn app(start: Start) -> (App, egui::Context) {
        let ctx = egui::Context::default();
        (App::new(&ctx, true, start), ctx)
    }

    /// Draws one frame of a tall window and returns every text with its place.
    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<Event>) -> Vec<(String, Rect)> {
        fn texts(s: &Shape, v: &mut Vec<(String, Rect)>) {
            match s {
                Shape::Vec(l) => l.iter().for_each(|s| texts(s, v)),
                Shape::Text(t) => v.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
                _ => {}
            }
        }
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0], 1400.0))), events, ..Default::default() };
        let out = ctx.run_ui(input, |ui| app.draw(ui));
        let mut v = vec![];
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut v));
        v
    }

    fn click(app: &mut App, ctx: &egui::Context, text: &str) {
        frame(app, ctx, vec![]);
        let shown = frame(app, ctx, vec![]);
        let pos = shown.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text} in {shown:?}")).1.center();
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        for e in [Event::PointerMoved(pos), button(true), button(false)] {
            frame(app, ctx, vec![e]);
        }
    }

    fn has(app: &mut App, ctx: &egui::Context, text: &str) -> bool {
        frame(app, ctx, vec![]);
        frame(app, ctx, vec![]).iter().any(|(t, _)| t.contains(text))
    }

    fn wait(app: &mut App) {
        app.check.take().expect("a check").join().unwrap();
    }

    #[test]
    fn everything_fits_the_window() {
        for start in [Start::Disk(0), Start::Disk(1), Start::Disk(2), Start::Disk(3), Start::Settings] {
            let (mut a, ctx) = app(start);
            a.details = true;
            a.shared.state().disks[0].name = "Очень длинное имя диска, которое никак не влезает в узкий список слева".into();
            frame(&mut a, &ctx, vec![]);
            for (t, r) in frame(&mut a, &ctx, vec![]) {
                assert!(r.left() >= 0.0 && r.right() <= SIZE[0] - 10.0, "{t} {r:?}");
            }
        }
    }

    #[test]
    fn disks_are_chosen() {
        let (mut a, ctx) = app(Start::Disk(0));
        assert!(has(&mut a, &ctx, "PCIe 4.0 x4"));
        click(&mut a, &ctx, "WDC WD20EZRZ");
        assert_eq!(a.chosen, 2);
        assert!(has(&mut a, &ctx, "Подозрительные секторы: 3.") && !has(&mut a, &ctx, "Оценку ставит"));
        click(&mut a, &ctx, "Все данные SMART");
        assert!(has(&mut a, &ctx, "Оценку ставит"));
        click(&mut a, &ctx, "Kingston DataTraveler");
        assert!(has(&mut a, &ctx, "не сообщает") && has(&mut a, &ctx, "У USB-дисков"));
        click(&mut a, &ctx, "Настройки");
        assert!(a.in_settings && has(&mut a, &ctx, env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn check_asks_first() {
        let (mut a, ctx) = app(Start::Disk(2));
        click(&mut a, &ctx, "Проверить");
        assert!(a.check.is_none() && has(&mut a, &ctx, "Диск не в порядке"));
        click(&mut a, &ctx, "Не надо");
        assert!(!a.confirm && a.check.is_none());
        click(&mut a, &ctx, "Проверить");
        click(&mut a, &ctx, "Начать");
        wait(&mut a);
        assert!(a.shared.state().running.is_none());
        assert_eq!(a.shared.state().history.iter().filter(|r| r.disk == "demo2").count(), 1);
        assert!(has(&mut a, &ctx, "6\u{a0}842"));
    }

    #[test]
    fn check_is_cancelled() {
        let (mut a, _) = app(Start::Disk(0));
        let ctx = egui::Context::default();
        let d = a.shared.state().disks[0].clone();
        a.start(&ctx, &d, 'C');
        a.shared.cancel.store(true, Relaxed);
        wait(&mut a);
        let s = a.shared.state();
        assert!(s.running.is_none() && s.trouble.is_none() && s.history.len() == 2);
    }

    #[test]
    fn history_is_cleared_after_a_second_click() {
        let (mut a, ctx) = app(Start::Settings);
        click(&mut a, &ctx, "Очистить историю скорости");
        assert_eq!(a.shared.state().history.len(), 2);
        click(&mut a, &ctx, "Точно очистить?");
        assert!(a.shared.state().history.is_empty() && has(&mut a, &ctx, "Очистить историю скорости"));
    }

    #[test]
    fn a_disk_may_vanish() {
        let (mut a, ctx) = app(Start::Disk(3));
        a.shared.state().disks.truncate(1);
        assert!(has(&mut a, &ctx, "Samsung SSD 980 PRO"));
        a.shared.state().disks.clear();
        a.confirm = true;
        assert!(has(&mut a, &ctx, "Диски не найдены") && !a.confirm);
    }
}
