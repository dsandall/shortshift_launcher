//! The installer window (egui/eframe: one binary, the same code on Windows, macOS and
//! Linux). It runs the same setup as `shortshift setup` on a worker thread, shows the
//! steps, and a built-in terminal following everything setup runs. It is the only
//! terminal: setup's helper programs run without windows of their own.

use crate::plan::{self, Choices, Editor, State, Task};
use crate::report::{self, Event};
use eframe::egui;
use egui::{Color32, FontId, text::LayoutJob, text::TextFormat};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

enum Phase {
    Ready,
    Running,
    /// the core finished: Ok(restart needed) or its error; extras may still run
    Finished(Result<bool, String>),
}

/// One line of the terminal pane.
enum Line {
    /// a row started: its title
    Step(String),
    /// anything setup said or a command printed; `$ …` lines are commands
    Text(String),
}

/// The options card's choices, read by setup when it starts.
static CHOICES: Mutex<Option<Choices>> = Mutex::new(None);

pub fn choices() -> Choices {
    CHOICES.lock().expect("choices").unwrap_or_default()
}

type Action = fn() -> Result<(), String>;

pub struct App {
    rx: Option<Receiver<Event>>,
    rows: Vec<(Task, State, String)>,
    log: Vec<Line>,
    phase: Phase,
    choices: Choices,
    /// the terminal shows only its last lines until expanded (or setup fails)
    expanded: bool,
    /// log length at the last frame: new lines scroll the terminal to its end
    shown: usize,
    /// the close button (or the window's ✕) was pressed while something still runs
    confirm_close: bool,
    /// the student said to close anyway
    allow_close: bool,
    /// "Restart now" was pressed while extras still run: restart once they finish
    restart_when_done: bool,
    setup: fn() -> Result<bool, String>,
    open_examples: Action,
    open_terminal: Action,
    logo: Option<egui::TextureHandle>,
    surfer_logo: Option<egui::TextureHandle>,
}

/// The shortshift app icon (assets/logo), for the window and the header.
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/png/shortshift-icon-192.png");
/// Surfer's own logo (surfer-project, EUPL-1.2; see THIRD_PARTY.md), for its option.
const SURFER_PNG: &[u8] = include_bytes!("../assets/surfer-logo.png");
/// The full shifter mark, for the window's header.
const MARK_PNG: &[u8] = include_bytes!("../../../assets/logo/png/shortshift-mark-512.png");

impl App {
    fn new(setup: fn() -> Result<bool, String>, open_examples: Action, open_terminal: Action) -> Self {
        App {
            rx: None,
            rows: Vec::new(),
            log: Vec::new(),
            phase: Phase::Ready,
            choices: Choices::default(),
            logo: None,
            surfer_logo: None,
            expanded: false,
            shown: 0,
            confirm_close: false,
            allow_close: false,
            restart_when_done: false,
            setup,
            open_examples,
            open_terminal,
        }
    }

    fn start(&mut self) {
        let (tx, rx) = channel();
        report::attach_gui(tx);
        self.rx = Some(rx);
        *CHOICES.lock().expect("choices") = Some(self.choices);
        self.phase = Phase::Running;
        let setup = self.setup;
        std::thread::spawn(move || {
            let r = setup();
            report::send(Event::Done(r));
        });
    }

    fn states(&self) -> Vec<(Task, State)> {
        self.rows.iter().map(|r| (r.0, r.1)).collect()
    }

    /// What closing the window now would cut short.
    /// While the core runs, every row not finished; after it, the extras still going.
    fn unfinished(&self) -> Vec<&str> {
        let core_running = matches!(self.phase, Phase::Running);
        self.rows
            .iter()
            .filter(|r| !r.1.finished() && (core_running || !r.0.gates_ready()))
            .map(|r| r.2.as_str())
            .collect()
    }

    fn drain(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(e) = rx.try_recv() {
            match e {
                Event::Plan(tasks) => {
                    self.rows = tasks.into_iter().map(|t| (t, State::Pending, t.title().to_string())).collect();
                }
                Event::Row(t, st, title) => {
                    if st == State::Running {
                        self.log.push(Line::Step(title.clone()));
                    }
                    if let Some(r) = self.rows.iter_mut().find(|r| r.0 == t) {
                        r.1 = st;
                        r.2 = title;
                    }
                }
                Event::Line(l) => {
                    for part in l.lines() {
                        self.log.push(Line::Text(part.to_string()));
                    }
                }
                Event::Done(r) => {
                    // the core row that was running failed, or waits for the restart
                    for row in self.rows.iter_mut().filter(|r| r.0.gates_ready() && r.1 == State::Running) {
                        row.1 = match &r {
                            Ok(_) => State::Pending,
                            Err(_) => State::Failed,
                        };
                    }
                    if r.is_err() {
                        self.expanded = true;
                    }
                    self.phase = Phase::Finished(r);
                }
            }
        }
    }

    fn plain_log(&self) -> String {
        self.log
            .iter()
            .map(|l| match l {
                Line::Step(title) => format!("\n== {title}"),
                Line::Text(t) => t.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// terminal palette (dark, low-contrast chrome, readable text)
const TERM_BG: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
const TERM_BAR: Color32 = Color32::from_rgb(0x20, 0x23, 0x2a);
const TERM_EDGE: Color32 = Color32::from_rgb(0x2c, 0x30, 0x3a);
const FG: Color32 = Color32::from_rgb(0xc9, 0xcd, 0xd6);
const DIM: Color32 = Color32::from_rgb(0x7c, 0x83, 0x93);
const PROMPT: Color32 = Color32::from_rgb(0x7e, 0xc6, 0x99);
const CMD: Color32 = Color32::from_rgb(0xe8, 0xea, 0xef);
const STEP: Color32 = Color32::from_rgb(0x7a, 0xb4, 0xf0);
const OK: Color32 = Color32::from_rgb(0x8f, 0xd0, 0x8a);
const WARN: Color32 = Color32::from_rgb(0xe5, 0xc0, 0x7b);
const ERR: Color32 = Color32::from_rgb(0xf0, 0x7f, 0x78);
const FONT: f32 = 12.5;
// window accents
const ACCENT: Color32 = Color32::from_rgb(0x2f, 0x6f, 0xd6);
const GOOD: Color32 = Color32::from_rgb(60, 170, 90);
const BAD: Color32 = Color32::from_rgb(210, 70, 60);
/// warnings in the window (the terminal's WARN is too pale on its light background)
const CAUTION: Color32 = Color32::from_rgb(0xa8, 0x5f, 0x00);

/// The one button a phase wants pressed: filled, so it reads as the next thing to do.
fn primary(text: &str, size: f32, min: egui::Vec2) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).size(size).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .corner_radius(8)
        .min_size(min)
}

/// How a plain line of output is coloured.
fn text_color(t: &str) -> Color32 {
    let l = t.to_ascii_lowercase();
    if ["error", "failed", "stopped", "cannot", "denied", "declined"]
        .iter()
        .any(|w| l.contains(w))
    {
        ERR
    } else if l.contains("warning") || l.contains("not installed") || l.starts_with("wsl: ") {
        WARN
    } else if ["successfully", "is installed", "already installed", "is running", "done.", "finished"]
        .iter()
        .any(|w| l.contains(w))
    {
        OK
    } else {
        FG
    }
}

fn line_job(line: &Line) -> LayoutJob {
    let mono = FontId::monospace(FONT);
    let fmt = |c: Color32| TextFormat { font_id: mono.clone(), color: c, ..Default::default() };
    let mut job = LayoutJob::default();
    match line {
        Line::Step(title) => {
            job.append("== ", 0.0, fmt(DIM));
            job.append(title, 0.0, fmt(STEP));
        }
        Line::Text(t) => match t.strip_prefix("$ ") {
            Some(cmd) => {
                job.append("$ ", 0.0, fmt(PROMPT));
                job.append(cmd, 0.0, fmt(CMD));
            }
            None => job.append(t, 0.0, fmt(text_color(t))),
        },
    }
    job
}

/// The built-in terminal: a dark pane with a title bar, coloured output that follows the
/// end, and a blinking cursor while setup runs.
fn terminal(ui: &mut egui::Ui, app: &mut App) {
    // follow the end whenever lines arrive (stick_to_bottom alone loses it on large bursts)
    let grew = app.log.len() != app.shown;
    app.shown = app.log.len();
    let running = matches!(app.phase, Phase::Running);
    egui::Frame::new()
        .fill(TERM_BG)
        .stroke(egui::Stroke::new(1.0, TERM_EDGE))
        .corner_radius(8)
        .show(ui, |ui| {
            if app.expanded {
                ui.set_min_size(ui.available_size());
            } else {
                ui.set_width(ui.available_width());
            }
            // title bar
            egui::Frame::new()
                .fill(TERM_BAR)
                .corner_radius(egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 })
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        for c in [(0xee, 0x6a, 0x5f), (0xf5, 0xbd, 0x4f), (0x61, 0xc5, 0x54)] {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 5.0, Color32::from_rgb(c.0, c.1, c.2));
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("shortshift setup").monospace().size(FONT).color(DIM));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let copy = egui::Button::new(egui::RichText::new("Copy").size(FONT).color(DIM)).frame(false);
                            if ui.add(copy).on_hover_text("Copy the whole log").clicked() {
                                ui.ctx().copy_text(app.plain_log());
                            }
                            let (label, hint) = if app.expanded {
                                ("Show less", "Show only the last lines")
                            } else {
                                ("Show all", "Show the whole log")
                            };
                            let toggle = egui::Button::new(egui::RichText::new(label).size(FONT).color(DIM)).frame(false);
                            if ui.add(toggle).on_hover_text(hint).clicked() {
                                app.expanded = !app.expanded;
                                app.shown = usize::MAX; // scroll to the end after the resize
                            }
                        });
                    });
                });
            // collapsed: about three lines, following the end
            let compact = 3.0 * (FONT + 4.0) + 16.0;
            let area = egui::ScrollArea::vertical().stick_to_bottom(true);
            let area = if app.expanded {
                area.auto_shrink([false, false])
            } else {
                area.auto_shrink([false, true]).max_height(compact).min_scrolled_height(compact)
            };
            area.show(ui, |ui| {
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let width = ui.available_width();
                        if app.log.is_empty() {
                            let hint = match app.phase {
                                Phase::Ready => "Commands and their output appear here.",
                                _ => "",
                            };
                            ui.label(egui::RichText::new(hint).monospace().size(FONT).color(DIM));
                        }
                        for (i, line) in app.log.iter().enumerate() {
                            if matches!(line, Line::Step(..)) && i > 0 && app.expanded {
                                ui.add_space(6.0);
                            }
                            let mut job = line_job(line);
                            job.wrap.max_width = width;
                            ui.add(egui::Label::new(job).selectable(true));
                        }
                        if grew {
                            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                        }
                        if running {
                            let t = ui.input(|i| i.time);
                            let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, FONT + 3.0), egui::Sense::hover());
                            if (t * 1.8) as i64 % 2 == 0 {
                                ui.painter().rect_filled(r, 1.0, FG);
                            }
                        }
                    });
                });
        });
}

/// A small square badge drawn in code (no image assets, no third-party logos).
enum Badge {
    Usb,
    Chip,
    Code,
    Wave,
}

fn badge(ui: &mut egui::Ui, b: Badge) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
    let p = ui.painter();
    let (bg, fg) = match b {
        Badge::Usb => (Color32::from_rgb(0x6a, 0x5a, 0xcd), Color32::WHITE),
        Badge::Chip => (Color32::from_rgb(0x2e, 0x8b, 0x57), Color32::WHITE),
        Badge::Code => (Color32::from_rgb(0x1f, 0x7a, 0xd6), Color32::WHITE),
        Badge::Wave => (Color32::from_rgb(0xc2, 0x5a, 0x1e), Color32::WHITE),
    };
    p.rect_filled(r, 7.0, bg);
    let c = r.center();
    match b {
        Badge::Usb => {
            p.text(c, egui::Align2::CENTER_CENTER, "USB", FontId::proportional(10.5), fg);
        }
        Badge::Wave => {
            // a square wave
            let (x0, x1, lo, hi) = (r.left() + 6.0, r.right() - 6.0, c.y + 5.0, c.y - 5.0);
            let w = (x1 - x0) / 4.0;
            let pts = vec![
                egui::pos2(x0, lo), egui::pos2(x0 + w, lo), egui::pos2(x0 + w, hi),
                egui::pos2(x0 + 2.0 * w, hi), egui::pos2(x0 + 2.0 * w, lo), egui::pos2(x0 + 3.0 * w, lo),
                egui::pos2(x0 + 3.0 * w, hi), egui::pos2(x1, hi),
            ];
            p.add(egui::Shape::line(pts, egui::Stroke::new(1.8, fg)));
        }
        Badge::Code => {
            p.text(c, egui::Align2::CENTER_CENTER, "</>", FontId::monospace(12.0), fg);
        }
        Badge::Chip => {
            let body = egui::Rect::from_center_size(c, egui::vec2(13.0, 13.0));
            let stroke = egui::Stroke::new(1.4, fg);
            for k in 0..3 {
                let o = -4.0 + 4.0 * k as f32;
                p.line_segment([egui::pos2(c.x + o, body.top() - 3.5), egui::pos2(c.x + o, body.top())], stroke);
                p.line_segment([egui::pos2(c.x + o, body.bottom()), egui::pos2(c.x + o, body.bottom() + 3.5)], stroke);
                p.line_segment([egui::pos2(body.left() - 3.5, c.y + o), egui::pos2(body.left(), c.y + o)], stroke);
                p.line_segment([egui::pos2(body.right(), c.y + o), egui::pos2(body.right() + 3.5, c.y + o)], stroke);
            }
            p.rect_filled(body, 2.0, fg);
            p.rect_filled(body.shrink(3.0), 1.0, bg);
        }
    }
}

/// The installer's choices, in their own card above the step list.
fn options_card(ui: &mut egui::Ui, c: &mut Choices, surfer_logo: Option<&egui::TextureHandle>) {
    // found once at start-up (crate::vivado), never on repaint
    let found = crate::vivado::startup_detection();
    let (vivado_on, vivado_text) = crate::plan::vivado_row(found.as_ref().map(|d| d.version.as_str()));
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // one line per option: checkbox, badge, title, the product's name, what it does
            // (and a link); `enabled` false draws a box the student cannot change (Vivado)
            let row = |ui: &mut egui::Ui, on: &mut bool, enabled: bool, b: Badge, logo: Option<&egui::TextureHandle>, title: &str, name: &str, what: &str, link: Option<(&str, &str)>| {
                ui.horizontal(|ui| {
                    ui.add_enabled(enabled, egui::Checkbox::without_text(on));
                    match logo {
                        Some(tex) => {
                            // the product's own logo, on a light tile so a dark logo reads on dark themes
                            let (r, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 7.0, Color32::from_rgb(0xf4, 0xf5, 0xf7));
                            egui::Image::new(tex).paint_at(ui, r.shrink(3.0));
                        }
                        None => badge(ui, b),
                    }
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(egui::RichText::new(title).strong());
                    if !name.is_empty() {
                        ui.label(egui::RichText::new(name).color(ui.visuals().hyperlink_color));
                    }
                    ui.label(egui::RichText::new(what).weak().size(12.0));
                    if let Some((text, url)) = link {
                        ui.hyperlink_to(egui::RichText::new(text).size(12.0), url);
                    }
                });
                ui.add_space(3.0);
            };
            let section = |ui: &mut egui::Ui, s: &str| {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(s).strong());
                ui.add_space(4.0);
            };
            section(ui, "Toolchains");
            row(ui, &mut c.openxc7, true, Badge::Chip, None, "openxc7", "", "open source (Yosys + nextpnr), the default", None);
            row(ui, &mut c.opensstore, true, Badge::Chip, None, "opensstore", "", "split-flow builds and comparisons", None);
            let mut v = vivado_on;
            let amd = ("get it from AMD", "https://www.amd.com/en/products/software/adaptive-socs-and-fpgas/vivado.html");
            row(ui, &mut v, false, Badge::Chip, None, "Vivado", "", &vivado_text, (!vivado_on).then_some(amd));
            section(ui, "Editors");
            row(ui, &mut c.codium, true, Badge::Code, None, "VSCodium", "", "open-source build of VS Code", None);
            row(ui, &mut c.vscode, true, Badge::Code, None, "Visual Studio Code", "", "Microsoft's build", None);
            ui.label(egui::RichText::new("Either gets Verilog highlighting and Vaporview, the waveform viewer.").weak().size(12.0));
            section(ui, "Board and extras");
            row(ui, &mut c.usbipd, true, Badge::Usb, None, "USB flashing", "usbipd-win", "the board's USB in the Linux system", None);
            row(ui, &mut c.surfer, true, Badge::Wave, surfer_logo, "Waveform viewer app", "Surfer", "a separate app", None);
        });
}

/// What to do once the core is done, as copyable commands (not in the terminal pane).
/// Extras still installing are named, so nobody closes the window on them unawares.
fn next_steps(ui: &mut egui::Ui, toolchain: bool, editor: Option<Editor>, still: &[&str], open_terminal: Action, log: &mut Vec<Line>) {
    egui::Frame::new()
        .fill(GOOD.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.5, GOOD))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let head = if still.is_empty() { "Setup is done" } else { "Ready to build" };
                    ui.label(egui::RichText::new(head).size(18.0).strong());
                    ui.label("Open the shortshift terminal: press the Windows key, type shortshift, press Enter.");
                    ui.label(egui::RichText::new("It opens in the Linux system, in ~/ss-examples.").weak());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary("Open the terminal", 15.0, egui::vec2(150.0, 34.0))).clicked()
                        && let Err(e) = open_terminal()
                    {
                        log.push(Line::Text(format!("cannot open the terminal: {e}. Open PowerShell and run `wsl -d shortshift`")));
                    }
                });
            });
            ui.add_space(6.0);
            ui.label("Then run these commands in order:");
            ui.add_space(4.0);
            let mut rows = Vec::new();
            if !toolchain {
                rows.push(("Install the toolchain", "shortshift install openxc7"));
            }
            rows.push(("Go to an example", "cd ~/ss-examples/rca"));
            rows.push(("Simulate it", "shortshift sim"));
            rows.push(("Build it", "shortshift build"));
            rows.push(("Program the board (plug it in first)", "shortshift flash"));
            // VSCodium is the editor; VS Code only when the student picked it
            let open = if editor == Some(Editor::VsCode) { "code ." } else { "codium ." };
            rows.push(("Open it in the editor", open));
            // label, command, Copy: the commands line up in one column
            egui::Grid::new("next-steps").num_columns(3).spacing([14.0, 5.0]).show(ui, |ui| {
                for (i, (what, c)) in rows.iter().enumerate() {
                    ui.label(format!("{}.  {what}", i + 1));
                    ui.add(egui::Label::new(egui::RichText::new(*c).monospace()).selectable(true));
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(c.to_string());
                    }
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("From PowerShell instead: run wsl -d shortshift first, then cd ~/ss-examples/rca.")
                    .weak()
                    .size(12.0),
            );
            if !still.is_empty() {
                ui.add_space(6.0);
                ui.colored_label(CAUTION, format!("Still installing: {}. Keep this window open until it finishes.", still.join(", ")));
            }
        });
}

/// The one thing to do next when WSL was just installed: a big, unmissable restart.
/// Pressed while extras still install, it restarts as soon as they finish.
fn restart_callout(ui: &mut egui::Ui, still: &[&str], restart_when_done: &mut bool) {
    egui::Frame::new()
        .fill(ACCENT.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.5, ACCENT))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("Restart Windows to continue").size(20.0).strong());
                    ui.add_space(2.0);
                    ui.label("WSL needs one restart. Setup continues on its own after you sign in.");
                    if !still.is_empty() {
                        let what = if *restart_when_done { "Restarting once this finishes" } else { "Still installing" };
                        ui.colored_label(CAUTION, format!("{what}: {}.", still.join(", ")));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if *restart_when_done { "Waiting ..." } else { "Restart now" };
                    if ui
                        .add_enabled(!*restart_when_done, primary(label, 17.0, egui::vec2(150.0, 42.0)))
                        .clicked()
                    {
                        *restart_when_done = true;
                    }
                });
            });
        });
}

fn restart_windows() {
    let mut c = std::process::Command::new("shutdown.exe");
    c.args(["/r", "/t", "0"]);
    report::spawn_detached(c);
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        let ctx = &ctx;
        // test hook: start without a click (automated installs, input-less VMs)
        let auto = RESUME.load(std::sync::atomic::Ordering::Relaxed)
            || std::env::var_os("SHORTSHIFT_SETUP_AUTOSTART").is_some();
        if matches!(self.phase, Phase::Ready) && auto {
            self.start();
        }
        self.drain();
        let still: Vec<String> = plan::still_running(&self.states())
            .iter()
            .filter_map(|t| self.rows.iter().find(|r| r.0 == *t).map(|r| r.2.clone()))
            .collect();
        let mut still: Vec<&str> = still.iter().map(String::as_str).collect();
        // before a restart, downloads under way count too (cut off, they start over)
        if matches!(self.phase, Phase::Finished(Ok(true))) && crate::fetch::active() > 0 {
            still.push("downloads for after the restart");
        }
        if matches!(self.phase, Phase::Running) || !still.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.restart_when_done && still.is_empty() && matches!(self.phase, Phase::Finished(Ok(true))) {
            self.restart_when_done = false;
            restart_windows();
        }
        // closing while something still installs: say what, and ask first
        let unfinished: Vec<String> = self.unfinished().into_iter().map(String::from).collect();
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && !unfinished.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        if unfinished.is_empty() {
            self.confirm_close = false;
        }
        egui::CentralPanel::default().show(root, |ui| {
            if self.surfer_logo.is_none() {
                self.surfer_logo = eframe::icon_data::from_png_bytes(SURFER_PNG).ok().map(|i| {
                    let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                    ctx.load_texture("surfer-logo", img, egui::TextureOptions::LINEAR)
                });
            }
            if self.logo.is_none() {
                self.logo = eframe::icon_data::from_png_bytes(MARK_PNG).ok().map(|i| {
                    let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                    ctx.load_texture("shortshift-logo", img, egui::TextureOptions::LINEAR)
                });
            }
            ui.horizontal(|ui| {
                if let Some(logo) = &self.logo {
                    ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(64.0, 64.0)));
                    ui.add_space(4.0);
                }
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.heading(egui::RichText::new("shortshift").strong().size(26.0));
                    ui.label(egui::RichText::new("Build, simulate and flash FPGA designs").weak());
                });
            });
            ui.add_space(8.0);
            if matches!(self.phase, Phase::Ready) {
                let c = &mut self.choices;
                options_card(ui, c, self.surfer_logo.as_ref());
                ui.add_space(12.0);
            }
            // the rows appear once setup runs: before that the options are what matters, and
            // both together do not fit a 1280x800 laptop's work area. The extras follow the
            // core under their own heading: they may finish after it.
            let mut extras_head = false;
            for (task, st, title) in &self.rows {
                if !task.gates_ready() && !extras_head {
                    extras_head = true;
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Optional tools").weak().size(12.0));
                }
                ui.horizontal(|ui| {
                    // drawn, not glyphs: egui's bundled fonts lack ○ ✔ ✖
                    let dot = |ui: &mut egui::Ui, fill: Option<Color32>| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                        let p = ui.painter();
                        match fill {
                            Some(c) => p.circle_filled(r.center(), 5.0, c),
                            None => p.circle_stroke(r.center(), 4.5, egui::Stroke::new(1.2, Color32::GRAY)),
                        };
                    };
                    match st {
                        State::Pending => dot(ui, None),
                        State::Running => {
                            ui.add(egui::Spinner::new().size(14.0));
                        }
                        State::Done => dot(ui, Some(GOOD)),
                        State::Skipped => dot(ui, Some(WARN)),
                        State::Failed => dot(ui, Some(BAD)),
                    };
                    // a row in progress (or one that failed) stands out
                    match st {
                        State::Running | State::Failed => ui.label(egui::RichText::new(title).strong()),
                        _ => ui.label(title),
                    };
                    if *st == State::Failed && !task.gates_ready() {
                        ui.label(egui::RichText::new("failed: the log below says why").weak().size(12.0));
                    }
                });
            }
            match &self.phase {
                Phase::Finished(Ok(true)) => {
                    ui.add_space(10.0);
                    restart_callout(ui, &still, &mut self.restart_when_done);
                }
                // the done card as soon as `shortshift build` works: the core rows are done
                Phase::Finished(Ok(false)) if plan::ready(&self.states()) => {
                    ui.add_space(10.0);
                    let toolchain = self.rows.iter().any(|r| r.0 == Task::Toolchain && r.1 == State::Done);
                    next_steps(ui, toolchain, self.choices.editors().first().copied(), &still, self.open_terminal, &mut self.log);
                }
                Phase::Finished(Err(e)) => {
                    ui.add_space(8.0);
                    ui.colored_label(BAD, format!("Setup stopped: {e}"));
                    ui.label(egui::RichText::new("For help, press Copy below and send the log.").weak());
                }
                _ => {}
            }
            if self.confirm_close {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.colored_label(
                        CAUTION,
                        format!("Still installing: {}. Closing now stops installation. Double-click `shortshift.exe` later to finish.", unfinished.join(", ")),
                    );
                });
                ui.horizontal(|ui| {
                    if ui.button("Close anyway").clicked() {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Keep open").clicked() {
                        self.confirm_close = false;
                    }
                });
            }
            ui.add_space(10.0);
            // the actions sit above the terminal, where the eye already is
            let close = |app: &mut App| {
                if app.unfinished().is_empty() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    app.confirm_close = true;
                }
            };
            ui.horizontal(|ui| match &self.phase {
                Phase::Ready => {
                    if ui.add(primary("Install", 15.0, egui::vec2(120.0, 34.0))).clicked() {
                        self.start();
                    }
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("Windows may ask for administrator approval. Installing WSL needs one restart.")
                            .weak(),
                    );
                }
                Phase::Running => {
                    ui.spinner();
                    ui.label("Installing. Download progress appears below.");
                }
                Phase::Finished(Ok(true)) => {
                    let later = ui.button("Restart later");
                    if later.on_hover_text("Closes this window. Setup continues after the next restart.").clicked() {
                        close(self);
                    }
                }
                Phase::Finished(Ok(false)) => {
                    if ui.button("Open the examples folder").clicked()
                        && let Err(e) = (self.open_examples)()
                    {
                        self.log.push(Line::Text(format!("cannot open the examples: {e}")));
                    }
                    if ui.button("Close").clicked() {
                        close(self);
                    }
                }
                Phase::Finished(Err(_)) => {
                    if ui.button("Close").clicked() {
                        close(self);
                    }
                }
            });
            ui.add_space(8.0);
            terminal(ui, self);
        });
    }
}

/// Set when Windows restarted the installer after the WSL reboot (`shortshift.exe --resume`
/// from RunOnce): setup continues without another click, as the window promised.
pub static RESUME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn run(setup: fn() -> Result<bool, String>, open_examples: Action, open_terminal: Action) -> Result<(), String> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("shortshift setup")
            // fits a 1280x800 screen's work area (taskbar and title bar take ~110 px)
            .with_inner_size([700.0, 660.0])
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(LOGO_PNG).unwrap_or_default())),
        ..Default::default()
    };
    eframe::run_native(
        "shortshift setup",
        opts,
        Box::new(move |_cc| Ok(Box::new(App::new(setup, open_examples, open_terminal)))),
    )
    .map_err(|e| e.to_string())
}

/// A scripted install for previews and screenshots (`shortshift gui-demo`); runs nothing.
/// SHORTSHIFT_DEMO_RESTART: up to the restart; SHORTSHIFT_DEMO_DONE: no long pauses.
pub fn demo_setup() -> Result<bool, String> {
    let fast = std::env::var_os("SHORTSHIFT_DEMO_DONE").is_some();
    let pause = move |ms| std::thread::sleep(std::time::Duration::from_millis(if fast { ms / 10 } else { ms }));
    let c = Choices { vscode: true, ..choices() };
    report::plan(c.tasks());
    for t in [Task::Usbipd, Task::Editor, Task::Surfer] {
        report::row(t, State::Running, t.title());
    }
    report::say("Downloading the shortshift Linux system from GitHub Releases ...");
    report::row(Task::Command, State::Running, Task::Command.title());
    pause(300);
    report::row(Task::Command, State::Done, Task::Command.title());
    report::row(Task::Wsl, State::Running, Task::Wsl.title());
    report::say("$ wsl.exe --status");
    if std::env::var_os("SHORTSHIFT_DEMO_RESTART").is_some() {
        report::say("WSL is not installed. Installing it needs administrator approval and a restart.");
        pause(800);
        report::row(Task::Wsl, State::Done, "WSL (Windows Subsystem for Linux): restart to finish");
        report::row(Task::Usbipd, State::Done, Task::Usbipd.title());
        std::thread::spawn(move || {
            pause(20_000);
            report::row(Task::Editor, State::Done, Task::Editor.title());
            report::row(Task::Surfer, State::Done, Task::Surfer.title());
        });
        return Ok(true);
    }
    report::row(Task::Wsl, State::Done, Task::Wsl.title());
    report::row(Task::Usbipd, State::Done, Task::Usbipd.title());
    for (t, title, ms) in [
        (Task::Distro, Task::Distro.title(), 1500),
        (Task::User, "Linux user 'ann'", 400),
        (Task::Launcher, Task::Launcher.title(), 400),
        (Task::Docker, Task::Docker.title(), 800),
        (Task::Toolchain, Task::Toolchain.title(), 4000),
    ] {
        report::row(t, State::Running, title);
        pause(ms);
        report::row(t, State::Done, title);
    }
    std::thread::spawn(move || {
        pause(30_000);
        report::row(Task::Editor, State::Done, Task::Editor.title());
        report::row(Task::Surfer, State::Done, Task::Surfer.title());
    });
    Ok(false)
}

pub fn demo_examples() -> Result<(), String> {
    Ok(())
}
