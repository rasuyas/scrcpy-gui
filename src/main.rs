#![windows_subsystem = "windows"]

mod options;
mod update;

use eframe::egui::{self, Align, Color32, ComboBox, FontFamily, FontId, Layout, RichText, TextEdit, TextStyle, Ui, vec2};
use options::{Kind, Opt, QUALITY, START, Section, TABS, Values};
use std::{
    fs, io,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const APP_ID: &str = "scrcpy-gui";
const STORAGE_KEY: &str = "options";
const NICKNAMES_KEY: &str = "nicknames";
const DETECT_EVERY: Duration = Duration::from_secs(3);
/// How long scrcpy usually needs at most until the phone's window appears.
const STARTING: Duration = Duration::from_secs(8);
const GREEN: Color32 = Color32::from_rgb(0x1f, 0x7a, 0x3d);
const BLUE: Color32 = Color32::from_rgb(0x00, 0x67, 0xb8);
const COPIED: Duration = Duration::from_secs(2);
const CONTROL_WIDTH: f32 = 250.0;

fn main() -> eframe::Result {
    // Each window saves all settings, so a second one would undo the changes of the first.
    let lock = eframe::storage_dir(APP_ID).map(|dir| lock(&dir));
    if let Some(Err(fs::TryLockError::WouldBlock)) = lock {
        rfd::MessageDialog::new().set_title(APP_ID).set_description("scrcpy-gui is already open. Look for its window on the taskbar.").show();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 760.0])
            .with_min_inner_size([760.0, 480.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../icon/icon.png")).expect("a valid icon")),
        ..Default::default()
    };
    let result = eframe::run_native(
        APP_ID,
        options,
        Box::new(|cc| {
            let mut app = App::new(cc);
            app.check_for_update(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    );
    // Not at the start, when the old version may still be closing.
    update::clean_up();
    // The new version needs the lock.
    drop(lock);
    update::restart();
    result
}

/// Fails with `WouldBlock` while another window has the lock. Windows releases it when the program ends.
fn lock(dir: &Path) -> Result<fs::File, fs::TryLockError> {
    fs::create_dir_all(dir).map_err(fs::TryLockError::Error)?;
    let file = fs::File::options().create(true).write(true).truncate(false).open(dir.join("lock")).map_err(fs::TryLockError::Error)?;
    file.try_lock()?;
    Ok(file)
}

/// Whether a program has the file open, such as scrcpy while it records.
fn in_use(file: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    fs::File::options().read(true).share_mode(0).open(file).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// scrcpy.exe from the folder of this program or the closest parent folder, else from PATH.
fn find_scrcpy() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.ancestors().skip(1).map(|dir| dir.join("scrcpy.exe")).find(|p| p.is_file()))
        .unwrap_or_else(|| "scrcpy.exe".into())
}

fn command(program: &Path, flags: u32) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(flags);
    if let Some(dir) = program.parent().filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command
}

/// scrcpy validates all its arguments before it handles --version, so this is a dry run.
/// Returns its warnings if the arguments are valid, its errors otherwise.
fn check(scrcpy: &Path, args: &[String]) -> Result<Vec<String>, Vec<String>> {
    let output = command(scrcpy, CREATE_NO_WINDOW)
        .args(args)
        .args(["--pause-on-exit=false", "--version"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| vec![format!("Cannot run {}: {e}. Put this program in the scrcpy folder.", scrcpy.display())])?;
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<_> = text.lines().filter_map(|l| ["ERROR: ", "WARN: "].iter().find_map(|p| l.strip_prefix(p))).map(str::to_owned).collect();
    if output.status.success() {
        Ok(lines)
    } else if !lines.is_empty() {
        Err(lines)
    } else {
        // An option that this version of scrcpy does not know is reported without "ERROR: ", after a line with the version.
        let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("scrcpy ")).map(str::to_owned).collect();
        Err(if lines.is_empty() { vec![format!("{} stopped: {}", scrcpy.display(), output.status)] } else { lines })
    }
}

/// These need a console: to stop scrcpy with Ctrl+C, or because the user asked to see its messages.
fn needs_console(args: &[String]) -> bool {
    args.iter().any(|a| ["--no-window", "--print-fps"].contains(&a.as_str()) || a.starts_with("--pause-on-exit"))
}

struct Finished {
    code: Option<i32>,
    log: String,
}

/// A new log file for `run`. Not a pipe, which can stay open in the adb server that scrcpy starts, and breaks if this program is closed first.
fn log_file() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("scrcpy-gui-{}-{}.log", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)))
}

/// Runs scrcpy without a console until it ends.
fn run(scrcpy: &Path, args: &[String], log: &Path) -> Finished {
    let status = || -> io::Result<_> {
        let log = fs::File::create(log)?;
        command(scrcpy, CREATE_NO_WINDOW).args(args).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).status()
    };
    let status = status();
    let text = String::from_utf8_lossy(&fs::read(log).unwrap_or_default()).into_owned();
    let _ = fs::remove_file(log);
    match status {
        Ok(status) => Finished { code: status.code(), log: text },
        Err(e) => Finished { code: None, log: format!("Cannot start {}: {e}", scrcpy.display()) },
    }
}

/// A scrcpy without a console.
struct Mirroring {
    finished: Receiver<Finished>,
    record_file: Option<PathBuf>,
    log: PathBuf,
    since: Instant,
    /// Whether the phone's picture is probably visible.
    shown: bool,
}

/// Opens the folder of a file, with the file selected.
fn show_in_folder(file: &Path) -> io::Result<()> {
    // Explorer only understands backslashes, and its own way of quoting.
    let file = file.display().to_string().replace('/', "\\");
    Command::new(windows_dir().join("explorer.exe")).raw_arg(format!("/select,\"{file}\"")).spawn().map(drop)
}

/// What went wrong, in plain language.
fn explain(finished: &Finished) -> &'static str {
    // The log also lists phones that were not chosen, with their state.
    let log = &finished.log;
    if log.contains("Device is unauthorized") {
        "Your phone is asking for permission. Unlock it, tap Allow, then try again."
    } else if log.contains("Could not find") && log.contains("device") {
        "No phone was found. Follow the steps on the Start page, then try again."
    } else if log.contains("Multiple (") {
        "More than one phone is connected. Choose one on the Start page."
    } else if log.contains("Static surface pool size exceeded") {
        "The graphics card ran out of room for the picture. On the Picture page, under Advanced settings, turn off Hardware decoding."
    } else if finished.code == Some(2) {
        "The phone was disconnected. Check the cable or Wi-Fi, then try again."
    } else {
        "Mirroring stopped because of a problem."
    }
}

/// `(name, package)` for each app of `scrcpy --list-apps`: " - Name    package", or "*" for system apps.
/// After a name of 30 characters or more, the package is on the next line, after 34 spaces.
fn parse_apps(output: &str) -> Vec<(String, String)> {
    let mut apps: Vec<_> = output
        .replace("\r\n", "\n")
        .replace(&format!("\n{:34}", ""), " ")
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix(" - ").or_else(|| line.strip_prefix(" * "))?;
            let (name, package) = line.trim_end().rsplit_once(' ')?;
            Some((name.trim().to_owned(), package.to_owned()))
        })
        .collect();
    apps.sort_by_key(|(name, _)| name.to_lowercase());
    apps
}

#[derive(Clone, Debug, PartialEq)]
struct Device {
    serial: String,
    name: String,
    state: String,
}

impl Device {
    fn wireless(&self) -> bool {
        self.serial.contains(':') || self.serial.contains("adb-tls-connect")
    }

    fn state(&self) -> String {
        let how = if self.wireless() { "Wi-Fi" } else { "USB cable" };
        let state = match self.state.as_str() {
            "device" => "ready",
            "unauthorized" => "unlock the phone and tap Allow",
            "offline" => "not responding, reconnect it",
            other => other,
        };
        format!("{how}, {state}")
    }
}

/// The phone's own serial number, so that a nickname is the same over USB ("ABC") and Wi-Fi ("adb-ABC-x1y2z3._adb-tls-connect._tcp").
/// An address like 10.0.0.2:5555 does not contain it and has its own nickname.
fn phone_id(serial: &str) -> &str {
    let wireless = serial.strip_prefix("adb-").and_then(|s| s.split_once("._adb-tls-connect")).and_then(|(s, _)| s.rsplit_once('-'));
    wireless.map_or(serial, |(id, _)| id)
}

/// The states of a device, from scrcpy's adb_parser.c.
const STATES: &[&str] = &[
    "device", "unauthorized", "offline", "bootloader", "host", "recovery", "rescue", "sideload", "authorizing", "connecting", "detached",
];

/// One device for each line of `adb devices -l`. A serial can contain spaces, so look for the last word that is a state.
fn parse_devices(output: &str) -> Vec<Device> {
    output
        .lines()
        .skip_while(|l| !l.starts_with("List of devices"))
        .skip(1)
        .filter_map(|line| {
            let line = line.replace('\t', " ") + " ";
            let (at, state) = STATES.iter().filter_map(|state| Some((line.rfind(&format!(" {state} "))?, *state))).max()?;
            let name = line[at..].split_whitespace().find_map(|w| w.strip_prefix("model:")).unwrap_or("Phone").replace('_', " ");
            Some(Device { serial: line[..at].trim().into(), name, state: state.into() })
        })
        .collect()
}

type Devices = Result<Vec<Device>, String>;

fn devices(scrcpy: &Path) -> Devices {
    let output = command(&scrcpy.with_file_name("adb.exe"), CREATE_NO_WINDOW)
        .args(["devices", "-l"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Cannot look for phones, adb.exe did not start: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(parse_devices(&String::from_utf8_lossy(&output.stdout)))
}

fn in_background<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // The receiver is gone if a newer request replaced this one.
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

fn windows_dir() -> PathBuf {
    std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()).into()
}

/// Windows' own fonts, with a semibold weight for titles and symbols for the icons. Falls back to the built-in font.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let dir = windows_dir().join("Fonts");
    for file in ["segoeui.ttf", "seguisb.ttf", "seguisym.ttf"] {
        if let Ok(bytes) = fs::read(dir.join(file)) {
            fonts.font_data.insert(file.into(), Arc::new(egui::FontData::from_owned(bytes)));
        }
    }
    for (family, file) in [(FontFamily::Proportional, "segoeui.ttf"), (bold(), "seguisb.ttf")] {
        let mut names = vec![file.to_owned(), "seguisym.ttf".to_owned()];
        names.retain(|name| fonts.font_data.contains_key(name));
        names.extend(fallback.clone());
        fonts.families.insert(family, names);
    }
    fonts
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn title(text: &str, size: f32, ui: &Ui) -> RichText {
    RichText::new(text).font(FontId::new(size, bold())).color(ui.visuals().strong_text_color())
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let visuals = ui.visuals();
    egui::Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Asks a question. None while it is open, then whether the user agreed.
fn confirm(ctx: &egui::Context, question: &str, text: &str, yes: &str) -> Option<bool> {
    let modal = egui::Modal::new(egui::Id::unique(question)).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(20)).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(title(question, 18.0, ui));
        ui.label(text);
        ui.horizontal(|ui| {
            let agreed = ui.button(yes).clicked();
            if agreed || ui.button("Cancel").clicked() {
                ui.close();
            }
            agreed
        })
        .inner
    });
    modal.should_close().then_some(modal.inner)
}

/// On/off switch, as in the Windows settings.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(44.0, 24.0), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, ui.is_enabled(), *on, label));
    let position = ui.ctx().animate_bool_responsive(response.id, *on);
    let visuals = ui.style().interact(&response);
    let fill = if *on { BLUE } else { visuals.bg_fill };
    let stroke = if response.has_focus() { ui.visuals().selection.stroke } else { visuals.fg_stroke };
    ui.painter().rect(rect, 12.0, fill, stroke, egui::StrokeKind::Inside);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, position);
    let knob = if *on { Color32::WHITE } else { visuals.fg_stroke.color };
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 7.0, knob);
    response
}

/// scrcpy's objections to the arguments, and the options to change, with the page they are on.
struct Objection {
    summary: &'static str,
    message: String,
    places: Vec<(usize, &'static Opt)>,
}

fn object(scrcpy: &Path, args: &[String], errors: Vec<String>) -> Objection {
    if check(scrcpy, &[]).is_err() {
        return Objection { summary: "scrcpy could not start.", message: errors.join("\n"), places: vec![] };
    }
    // Not all messages name the option, but one with an invalid value gives the same message on its own.
    let invalid = args.iter().filter(|arg| check(scrcpy, std::slice::from_ref(arg)).as_ref() == Err(&errors));
    let message = errors.join("\n");
    let places = mentioned(&invalid.fold(message.clone(), |text, arg| text + " " + arg.split('=').next().unwrap()));
    Objection { summary: "Some settings do not work together or are not filled in correctly.", message, places }
}

/// The options that a text mentions, with the page they are on.
fn mentioned(text: &str) -> Vec<(usize, &'static Opt)> {
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
    let found = |opt: &&Opt| words.iter().any(|w| w.strip_prefix("--") == Some(opt.flag));
    TABS.iter().enumerate().flat_map(|(i, tab)| tab.sections.iter().flat_map(|s| s.opts).filter(found).map(move |o| (i, o))).collect()
}

struct Listing {
    opt: &'static Opt,
    pending: Option<Receiver<Finished>>,
    log: String,
    filter: String,
}

enum Update {
    NotChecked,
    Checking(Receiver<Result<Option<String>, String>>),
    /// The newer version, if there is one.
    Checked(Result<Option<String>, String>),
    Installing(String, Receiver<Result<(), String>>),
}

struct App {
    scrcpy: PathBuf,
    values: Values,
    /// By `phone_id`.
    nicknames: Values,
    tab: usize,
    checked_args: Option<Vec<String>>,
    checking: Option<Receiver<Result<Vec<String>, Objection>>>,
    check: Result<Vec<String>, Objection>,
    detecting: Option<Receiver<Devices>>,
    detected_at: Option<Instant>,
    devices: Devices,
    running: Vec<Mirroring>,
    saved: Option<PathBuf>,
    copied_at: Option<Instant>,
    problem: Option<(String, String)>,
    listing: Option<Listing>,
    open_advanced: bool,
    show_command: bool,
    confirm_reset: bool,
    confirm_replace: bool,
    update: Update,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_fonts(fonts());
        cc.egui_ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = vec2(8.0, 8.0);
            style.spacing.button_padding = vec2(12.0, 6.0);
            style.spacing.interact_size.y = 32.0;
            for (text, size) in [(TextStyle::Body, 14.5), (TextStyle::Button, 14.5), (TextStyle::Small, 13.0), (TextStyle::Monospace, 13.0)] {
                style.text_styles.get_mut(&text).unwrap().size = size;
            }
            // The built-in red and orange are hard to read, and text fields have no edge.
            let (error, warn, text) = if style.visuals.dark_mode {
                (Color32::from_rgb(0xff, 0x8a, 0x80), Color32::from_rgb(0xff, 0xb7, 0x4d), Color32::from_gray(180))
            } else {
                (Color32::from_rgb(0xb3, 0x1b, 0x1b), Color32::from_rgb(0x8a, 0x50, 0x00), Color32::from_gray(70))
            };
            (style.visuals.error_fg_color, style.visuals.warn_fg_color) = (error, warn);
            let widgets = &mut style.visuals.widgets;
            widgets.noninteractive.fg_stroke.color = text;
            widgets.inactive.bg_stroke = widgets.noninteractive.bg_stroke;
            for widget in [&mut widgets.noninteractive, &mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
                widget.corner_radius = 6.0.into();
            }
        });
        Self {
            scrcpy: find_scrcpy(),
            values: cc.storage.and_then(|s| eframe::get_value(s, STORAGE_KEY)).unwrap_or_else(options::defaults),
            nicknames: cc.storage.and_then(|s| eframe::get_value(s, NICKNAMES_KEY)).unwrap_or_default(),
            tab: 0,
            checked_args: None,
            checking: None,
            check: Ok(vec![]),
            detecting: None,
            detected_at: None,
            devices: Ok(vec![]),
            running: vec![],
            saved: None,
            copied_at: None,
            problem: None,
            listing: None,
            open_advanced: false,
            show_command: false,
            confirm_reset: false,
            confirm_replace: false,
            update: Update::NotChecked,
        }
    }

    fn set(&mut self, flag: &str, value: &str) {
        self.values.insert(flag.into(), value.into());
    }

    fn check_for_update(&mut self, ctx: &egui::Context) {
        self.update = Update::Checking(in_background(ctx, update::check));
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        match &self.update {
            Update::Checking(rx) => {
                if let Ok(result) = rx.try_recv() {
                    self.update = Update::Checked(result);
                }
            }
            Update::Installing(version, rx) => match rx.try_recv() {
                // `main` starts the new version when this window is closed.
                Ok(Ok(())) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Ok(Err(e)) => {
                    self.problem = Some(("The update could not be installed. You are still using the version you had.".into(), e));
                    self.update = Update::Checked(Ok(Some(version.clone())));
                }
                Err(_) => {}
            },
            _ => {}
        }
    }

    /// The version and the update button, from the bottom of the page list upwards.
    fn update_card(&mut self, ui: &mut Ui) {
        self.poll_update(ui.ctx());
        ui.add_space(4.0);
        // One line, because there is no room for more in the smallest window.
        match &self.update {
            Update::Checked(Ok(None)) => ui.small(format!("Version {} (latest)", update::VERSION)),
            Update::Checked(Err(e)) => ui.small(format!("Version {} (offline?)", update::VERSION)).on_hover_text(format!("Could not check for updates: {e}")),
            _ => ui.small(format!("Version {}", update::VERSION)),
        };
        let ctx = ui.ctx().clone();
        match &self.update {
            Update::Checked(Ok(Some(version))) => {
                let button = egui::Button::new(RichText::new(format!("Update to {version}")).color(Color32::WHITE)).fill(BLUE);
                if ui.add(button).on_hover_text("Downloads the new version from GitHub and restarts this app. Your settings are kept.").clicked() {
                    let version = version.clone();
                    self.update = Update::Installing(version.clone(), in_background(&ctx, move || update::install(&version)));
                }
            }
            Update::Installing(..) => _ = ui.add_enabled(false, egui::Button::new("Updating…")),
            Update::Checking(_) => _ = ui.add_enabled(false, egui::Button::new("Checking…")),
            Update::NotChecked | Update::Checked(_) => {
                if ui.button("Check for updates").clicked() {
                    self.check_for_update(&ctx);
                }
            }
        }
    }

    fn record_file(&self, args: &[String]) -> Option<PathBuf> {
        args.iter().find_map(|a| a.strip_prefix("--record=")).map(|file| self.scrcpy.with_file_name(file))
    }

    /// Launches, unless that would destroy a recording.
    fn start(&mut self, ctx: &egui::Context, args: &[String]) {
        match self.record_file(args) {
            Some(file) if in_use(&file) || self.running.iter().any(|m| m.record_file.as_ref() == Some(&file)) => {
                let message = "The recording file is in use. Stop that recording, or choose another file name on the Recording page.";
                self.problem = Some((message.into(), file.display().to_string()));
            }
            Some(file) if file.exists() => self.confirm_replace = true,
            _ => self.launch(ctx, args),
        }
    }

    fn launch(&mut self, ctx: &egui::Context, args: &[String]) {
        (self.problem, self.saved) = (None, None);
        if needs_console(args) {
            if let Err(e) = command(&self.scrcpy, CREATE_NEW_CONSOLE).args(args).spawn() {
                self.problem = Some(("Mirroring could not start.".into(), e.to_string()));
            }
            return;
        }
        let (record_file, log) = (self.record_file(args), log_file());
        let (scrcpy, args, path) = (self.scrcpy.clone(), args.to_vec(), log.clone());
        let finished = in_background(ctx, move || run(&scrcpy, &args, &path));
        self.running.push(Mirroring { finished, record_file, log, since: Instant::now(), shown: false });
    }

    fn poll(&mut self, ctx: &egui::Context, args: &[String]) {
        if self.checked_args.as_deref() != Some(args) {
            self.checked_args = Some(args.to_vec());
            let (scrcpy, args) = (self.scrcpy.clone(), args.to_vec());
            self.checking = Some(in_background(ctx, move || check(&scrcpy, &args).map_err(|errors| object(&scrcpy, &args, errors))));
        }
        if let Some(result) = self.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.check = result;
            self.checking = None;
        }

        match self.detecting.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(devices)) => (self.devices, self.detecting, self.detected_at) = (devices, None, Some(Instant::now())),
            Some(Err(TryRecvError::Disconnected)) => (self.detecting, self.detected_at) = (None, Some(Instant::now())),
            _ => {}
        }
        // Keep looking, so that plugging in a phone shows up by itself, but not while this window is in the background.
        if ctx.input(|i| i.focused) && self.detecting.is_none() && (self.keeps_looking() || self.detected_at.is_none()) {
            if self.detected_at.is_none_or(|t| t.elapsed() >= DETECT_EVERY) {
                let scrcpy = self.scrcpy.clone();
                self.detecting = Some(in_background(ctx, move || devices(&scrcpy)));
            } else {
                ctx.request_repaint_after(DETECT_EVERY);
            }
        }

        for mirroring in self.running.iter_mut().filter(|m| !m.shown) {
            // scrcpy reports the size of its first picture. Without picture or with fewer messages it does not, so do not wait forever.
            mirroring.shown = mirroring.since.elapsed() > STARTING || fs::read(&mirroring.log).is_ok_and(|log| String::from_utf8_lossy(&log).contains("INFO: Texture"));
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let (problem, saved) = (&mut self.problem, &mut self.saved);
        self.running.retain(|mirroring| match mirroring.finished.try_recv() {
            Ok(finished) => {
                if finished.log.contains("INFO: Recording complete") {
                    saved.clone_from(&mirroring.record_file);
                }
                if finished.code != Some(0) {
                    *problem = Some((explain(&finished).into(), finished.log));
                }
                false
            }
            Err(e) => e == TryRecvError::Empty,
        });
        if let Some(listing) = &mut self.listing
            && let Some(finished) = listing.pending.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            listing.pending = None;
            if finished.code == Some(0) {
                listing.log = finished.log;
            } else {
                self.problem = Some((explain(&finished).into(), finished.log));
                self.listing = None;
            }
        }
    }

    /// Looking for phones starts adb, which these options stop on purpose.
    fn keeps_looking(&self) -> bool {
        !["otg", "kill-adb-on-close"].iter().any(|flag| self.values.contains_key(*flag))
    }

    fn starting(&self) -> bool {
        self.running.iter().any(|m| !m.shown)
    }

    /// What the user should know before starting, and whether it is worth a warning color.
    fn status(&self) -> (String, bool) {
        let chosen = |flag| self.values.contains_key(flag);
        let ready: Vec<_> = self.devices.iter().flatten().filter(|d| d.state == "device").collect();
        let address = self.values.get("tcpip").is_some_and(|v| !v.trim().is_empty());
        if self.starting() {
            return ("Starting… The phone's window opens in a moment.".into(), false);
        }
        if !self.running.is_empty() {
            return ("Mirroring is on. Close the phone's window to stop.".into(), false);
        }
        if chosen("otg") || address || self.detected_at.is_none() || self.devices.is_err() {
            return (String::new(), false);
        }
        match (self.phone(), ready.as_slice()) {
            (_, []) => ("No phone connected yet. See the Start page.".into(), true),
            (Some(phone), _) if phone.state == "device" => (format!("{} is ready.", self.name(phone)), false),
            (None, _) if ["select-usb", "select-tcpip"].into_iter().any(chosen) => ("Ready.".into(), false),
            (None, _) if !chosen("serial") => ("Choose a phone on the Start page.".into(), true),
            _ => ("The phone you chose is not connected. See the Start page.".into(), true),
        }
    }

    /// The connected phone that will be mirrored: the chosen one, or else the only one that is ready.
    fn phone(&self) -> Option<&Device> {
        let mut devices = self.devices.iter().flatten();
        if let Some(serial) = self.values.get("serial") {
            return devices.find(|d| d.serial == *serial);
        }
        let mut ready = devices.filter(|d| d.state == "device");
        ready.next().filter(|_| ready.next().is_none())
    }

    fn name(&self, device: &Device) -> String {
        match self.nicknames.get(phone_id(&device.serial)).map_or("", |n| n.trim()) {
            "" => device.name.clone(),
            nickname => format!("{nickname} ({})", device.name),
        }
    }

    fn footer(&mut self, ui: &mut Ui, args: &[String]) {
        let error = ui.visuals().error_fg_color;
        let warn = ui.visuals().warn_fg_color;
        ui.add_space(10.0);
        if let Some((summary, details)) = self.problem.clone() {
            ui.horizontal(|ui| {
                ui.colored_label(error, format!("⚠ {summary}"));
                if ui.small_button("Dismiss").clicked() {
                    self.problem = None;
                }
            });
            if !details.trim().is_empty() {
                egui::CollapsingHeader::new("Technical details").id_salt("details").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| ui.monospace(details.trim()));
                });
            }
        }
        if let Some(file) = self.saved.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("✔ Recording saved: {}", file.file_name().unwrap_or_default().display())).on_hover_text(file.display().to_string());
                if ui.small_button("Open folder").clicked()
                    && let Err(e) = show_in_folder(&file)
                {
                    self.problem = Some(("The folder could not be opened.".into(), e.to_string()));
                }
                if ui.small_button("Dismiss").clicked() {
                    self.saved = None;
                }
            });
        }
        match &self.check {
            Err(objection) => {
                ui.colored_label(error, format!("⚠ {}", objection.summary));
                ui.label(&objection.message);
                ui.horizontal_wrapped(|ui| {
                    for &(tab, opt) in &objection.places {
                        if ui.button(format!("Go to {} › {}", TABS[tab].title, opt.label)).clicked() {
                            self.tab = tab;
                            self.open_advanced = !options::COMMON.contains(&opt.flag);
                        }
                    }
                });
            }
            Ok(notes) => {
                for note in notes {
                    ui.label(note);
                }
            }
        }
        if self.show_command {
            // In PowerShell, a program in the current folder needs its path.
            let mut line = options::command_line(if self.scrcpy.is_absolute() { r".\scrcpy.exe" } else { "scrcpy" }, args);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let copied = self.copied_at.is_some_and(|t| t.elapsed() < COPIED);
                if copied {
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                if ui.add(egui::Button::new(if copied { "✔ Copied" } else { "Copy command" }).min_size(vec2(125.0, 0.0))).clicked() {
                    ui.ctx().copy_text(line.clone());
                    self.copied_at = Some(Instant::now());
                }
                // Editing is discarded: the text is rebuilt every frame, but it can be selected.
                ui.add(TextEdit::multiline(&mut line).code_editor().desired_rows(2).desired_width(ui.available_width()))
                    .on_hover_text("The command that Start mirroring runs");
            });
        }
        let (status, attention) = self.status();
        ui.colored_label(if attention { warn } else { ui.visuals().text_color() }, status);
        ui.horizontal(|ui| {
            let button = egui::Button::new(RichText::new("Start mirroring").font(FontId::new(16.0, bold())).color(Color32::WHITE))
                .fill(GREEN)
                .min_size(vec2(180.0, 44.0));
            // Not while starting, because a double click would open two windows.
            let why_not = if self.starting() { "Starting…" } else { "Fix the problem above first" };
            if ui.add_enabled(self.check.is_ok() && !self.starting(), button).on_disabled_hover_text(why_not).clicked() {
                self.start(ui.ctx(), args);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Reset to default").clicked() {
                    self.confirm_reset = true;
                }
                ui.toggle_value(&mut self.show_command, "Show command");
            });
        });
        ui.add_space(8.0);
    }

    fn dialogs(&mut self, ctx: &egui::Context, args: &[String]) {
        if self.confirm_reset {
            let text = "Every setting on every page goes back to how it was when you first opened this app. Phone nicknames are kept.";
            if let Some(yes) = confirm(ctx, "Reset to default?", text, "Reset") {
                self.confirm_reset = false;
                if yes {
                    self.values = options::defaults();
                }
            }
        }
        if self.confirm_replace {
            let file = self.record_file(args).unwrap_or_default();
            let text = format!("{} already exists. Starting now deletes that video and records a new one.", file.display());
            if let Some(yes) = confirm(ctx, "Replace this recording?", &text, "Replace") {
                self.confirm_replace = false;
                if yes {
                    self.launch(ctx, args);
                }
            }
        }
        self.listing_dialog(ctx);
    }

    /// The answer of a "Look up on the phone" button. Clicking an app chooses it.
    fn listing_dialog(&mut self, ctx: &egui::Context) {
        let Some(listing) = &mut self.listing else { return };
        let mut chosen = None;
        let modal = egui::Modal::new(egui::Id::unique("listing")).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(20)).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(title(listing.opt.label, 18.0, ui));
            if listing.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Asking the phone…");
                });
            } else if listing.opt.flag == "list-apps" {
                ui.add(TextEdit::singleline(&mut listing.filter).hint_text("Search").desired_width(f32::INFINITY));
                let filter = listing.filter.to_lowercase();
                egui::ScrollArea::vertical().max_height(360.0).auto_shrink(false).show(ui, |ui| {
                    for (name, package) in parse_apps(&listing.log).into_iter().filter(|(n, p)| n.to_lowercase().contains(&filter) || p.contains(&filter)) {
                        if ui.selectable_label(false, name).on_hover_text(&package).clicked() {
                            chosen = Some(package);
                        }
                    }
                });
            } else {
                egui::ScrollArea::both().max_height(360.0).show(ui, |ui| ui.monospace(&listing.log));
            }
            if ui.button("Close").clicked() || chosen.is_some() {
                ui.close();
            }
        });
        if modal.should_close() {
            self.listing = None;
        }
        if let Some(package) = chosen {
            self.set("start-app", &package);
        }
    }

    fn phone_card(&mut self, ui: &mut Ui) {
        ui.label(title("Your phone", 15.0, ui));
        card(ui, |ui| {
            egui::Grid::new("phone").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                let label = ui.label("Choose phone").id;
                ui.horizontal(|ui| self.phone_picker(ui, label));
                ui.end_row();
                if let Some(phone) = self.phone().cloned() {
                    let label = ui.label("Nickname").id;
                    let nickname = self.nicknames.entry(phone_id(&phone.serial).into()).or_default();
                    ui.add(TextEdit::singleline(nickname).hint_text(&phone.name).desired_width(300.0)).labelled_by(label);
                    ui.end_row();
                }
            });
            match &self.devices {
                Err(message) => {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                }
                Ok(devices) if devices.is_empty() && self.detected_at.is_some() => {
                    ui.label(title("No phone found yet", 15.0, ui));
                    for step in [
                        "1.  On the phone, open Settings › About phone and tap Build number 7 times.",
                        "2.  Go back, open Developer options (often under System) and turn on USB debugging.",
                        "3.  Connect the phone to this computer with a USB cable.",
                        "4.  When the phone asks to allow USB debugging, tap Allow.",
                    ] {
                        ui.label(step);
                    }
                    ui.label(if self.keeps_looking() { "Your phone appears here by itself when it is connected." } else { "Then press Detect." });
                }
                Ok(_) => {}
            }
        });
        ui.add_space(12.0);
    }

    fn phone_picker(&mut self, ui: &mut Ui, label: egui::Id) {
        let serial = self.values.get("serial").cloned();
        let describe = |device: &Device| format!("{} – {}", self.name(device), device.state());
        let shown = match (&serial, self.phone()) {
            (_, Some(phone)) => describe(phone),
            (Some(serial), None) => format!("{} – not connected", self.nicknames.get(phone_id(serial)).filter(|n| !n.is_empty()).unwrap_or(serial)),
            (None, None) if self.devices.iter().flatten().next().is_some() => "Choose a phone".into(),
            (None, None) => "No phone found".into(),
        };
        let mut chosen = None;
        let overridden = options::overridden("serial", &self.values);
        ui.add_enabled_ui(overridden.is_none(), |ui| {
            let combo = ComboBox::from_id_salt("phone").width(300.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(serial.is_none(), "Any connected phone").clicked() {
                    chosen = Some(None);
                }
                for device in self.devices.iter().flatten() {
                    if ui.selectable_label(serial.as_ref() == Some(&device.serial), describe(device)).clicked() {
                        chosen = Some(Some(device.serial.clone()));
                    }
                }
            });
            combo.response.labelled_by(label).on_disabled_hover_text(overridden.unwrap_or_default());
        });
        match chosen {
            Some(Some(serial)) => self.set("serial", &serial),
            Some(None) => _ = self.values.remove("serial"),
            None => {}
        }
        if ui.button("Detect").on_hover_text("Look for connected phones now").clicked() {
            (self.detecting, self.detected_at) = (None, None);
        }
        if self.detected_at.is_none() {
            ui.spinner();
            ui.label("Looking…");
        }
    }

    fn quality_card(&mut self, ui: &mut Ui) {
        ui.label(title("Picture quality", 15.0, ui));
        card(ui, |ui| {
            let mut custom = true;
            ui.columns(QUALITY.len(), |columns| {
                for (ui, (name, about, settings)) in columns.iter_mut().zip(QUALITY) {
                    let mut values = self.values.clone();
                    values.extend(settings.map(|(flag, value)| (flag.to_owned(), value.to_owned())));
                    values.extend(options::recommended_bit_rate(&values).map(|rate| ("video-bit-rate".to_owned(), rate)));
                    let current = values == self.values;
                    custom &= !current;
                    ui.vertical_centered_justified(|ui| {
                        let button = egui::Button::selectable(current, RichText::new(*name).size(15.0)).frame_when_inactive(true);
                        if ui.add(button.min_size(vec2(0.0, 40.0))).clicked() {
                            self.values = values;
                        }
                        ui.small(*about);
                    });
                }
            });
            if custom {
                ui.label("You are using your own values from the Picture page.");
            }
        });
        ui.add_space(12.0);
    }

    fn section(&mut self, ui: &mut Ui, section: &'static Section, advanced: bool) {
        if section.opts(advanced).next().is_none() || !section.applies(&self.values) {
            return;
        }
        ui.label(title(section.title, 15.0, ui));
        card(ui, |ui| {
            for (i, opt) in section.opts(advanced).enumerate() {
                if i > 0 {
                    ui.separator();
                }
                self.row(ui, opt);
            }
        });
        ui.add_space(12.0);
    }

    /// Name and explanation on the left, control on the right.
    fn row(&mut self, ui: &mut Ui, opt: &'static Opt) {
        let overridden = options::overridden(opt.flag, &self.values);
        ui.add_enabled_ui(overridden.is_none(), |ui| {
            // Both sides are as high as a name with one line of help, so that they line up.
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - CONTROL_WIDTH - 2.0 * ui.spacing().item_spacing.x;
                let label = ui
                    .allocate_ui_with_layout(vec2(width, 40.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let label = ui.label(RichText::new(opt.label).color(ui.visuals().strong_text_color()));
                        ui.add(egui::Label::new(RichText::new(overridden.unwrap_or(opt.help)).small()).wrap());
                        label.id
                    })
                    .inner;
                ui.allocate_ui_with_layout(vec2(CONTROL_WIDTH, 40.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.set_min_width(CONTROL_WIDTH);
                    self.control(ui, opt, label);
                });
            });
        });
    }

    fn control(&mut self, ui: &mut Ui, opt: &'static Opt, label: egui::Id) {
        let old = self.values.get(opt.flag).cloned();
        let mut on = old.is_some();
        if matches!(opt.kind, Kind::Flag | Kind::OptText { .. }) && switch(ui, &mut on, opt.label).changed() {
            if on {
                self.set(opt.flag, "");
            } else {
                self.values.remove(opt.flag);
            }
        }
        match opt.kind {
            Kind::Flag => {}
            Kind::List => {
                if ui.button("Show list").labelled_by(label).clicked() {
                    let mut args = options::args(&[START], &self.values);
                    args.push(format!("--{}", opt.flag));
                    let scrcpy = self.scrcpy.clone();
                    let pending = Some(in_background(ui.ctx(), move || run(&scrcpy, &args, &log_file())));
                    self.listing = Some(Listing { opt, pending, log: String::new(), filter: String::new() });
                }
            }
            Kind::Choice { default, values } => {
                let current = self.values.get(opt.flag).cloned().unwrap_or_default();
                let shown = values.iter().find(|(v, _)| *v == current).map_or(default, |(_, l)| l);
                let combo = ComboBox::from_id_salt(opt.flag).width(CONTROL_WIDTH - 8.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                    if ui.selectable_label(current.is_empty(), default).clicked() {
                        self.values.remove(opt.flag);
                    }
                    for (value, label) in values {
                        if ui.selectable_label(*value == current, *label).clicked() {
                            self.values.insert(opt.flag.into(), (*value).into());
                        }
                    }
                });
                combo.response.labelled_by(label);
            }
            Kind::OptText { .. } if !on => {}
            Kind::Text { hint, presets } | Kind::OptText { hint, presets } => {
                let mut value = self.values.get(opt.flag).cloned().unwrap_or_default();
                let before = value.clone();
                if opt.flag == "record"
                    && ui.button("Browse…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Recording", &["mp4", "mkv", "m4a", "mka", "opus", "aac", "flac", "wav"])
                        .set_file_name("recording.mp4")
                        .save_file()
                {
                    value = path.display().to_string();
                }
                if !presets.is_empty() {
                    ComboBox::from_id_salt((opt.flag, "presets")).width(28.0).selected_text("").show_ui(ui, |ui| {
                        for preset in presets {
                            if ui.selectable_label(value == *preset, *preset).clicked() {
                                value = (*preset).into();
                            }
                        }
                    });
                }
                let width = ui.available_width() - 8.0;
                ui.add(TextEdit::singleline(&mut value).id_salt(opt.flag).hint_text(hint).desired_width(width).align(egui::Align2::LEFT_CENTER))
                    .labelled_by(label);
                if value != before {
                    if value.is_empty() && matches!(opt.kind, Kind::Text { .. }) {
                        self.values.remove(opt.flag);
                    } else {
                        self.values.insert(opt.flag.into(), value);
                    }
                }
            }
        }
        if ["max-size", "max-fps", "video-codec"].contains(&opt.flag)
            && self.values.get(opt.flag) != old.as_ref()
            && let Some(rate) = options::recommended_bit_rate(&self.values)
        {
            self.set("video-bit-rate", &rate);
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        let tab = TABS[self.tab];
        ui.label(title(tab.title, 24.0, ui));
        ui.label(tab.about);
        ui.add_space(12.0);
        if self.tab == 0 {
            self.phone_card(ui);
            self.quality_card(ui);
        }
        for section in tab.sections {
            self.section(ui, section, false);
        }
        let sections = || tab.sections.iter().filter(|s| s.applies(&self.values));
        let in_use = sections().flat_map(|s| s.opts(true)).filter(|o| self.values.contains_key(o.flag));
        // The phone is chosen at the top of the page.
        let in_use = in_use.filter(|o| o.flag != "serial").count();
        let heading = if in_use == 0 { "Advanced settings".into() } else { format!("Advanced settings ({in_use} in use)") };
        let open = std::mem::take(&mut self.open_advanced).then_some(true);
        egui::CollapsingHeader::new(RichText::new(heading).size(15.0)).id_salt(self.tab).open(open).show_unindented(ui, |ui| {
            ui.label("Most people never need these.");
            ui.add_space(4.0);
            for section in tab.sections {
                self.section(ui, section, true);
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let args = options::args(TABS, &self.values);
        self.poll(&ctx, &args);

        egui::Panel::left("pages").exact_size(176.0).resizable(false).show(ui, |ui| {
            ui.add_space(12.0);
            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for (i, tab) in TABS.iter().enumerate() {
                    let button = egui::Button::selectable(self.tab == i, (tab.icon, RichText::new(tab.title).size(15.0)));
                    let response = ui.add(button.min_size(vec2(0.0, 40.0)));
                    // Without the icon, which a screen reader would read aloud.
                    response.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, self.tab == i, tab.title));
                    if response.clicked() {
                        self.tab = i;
                    }
                }
            });
            ui.with_layout(Layout::bottom_up(Align::Min).with_cross_justify(true), |ui| self.update_card(ui));
        });
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(20, 2));
        egui::Panel::bottom("start").frame(frame).show(ui, |ui| self.footer(ui, &args));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(self.tab).auto_shrink(false).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 16, top: 8, bottom: 16 }).show(ui, |ui| self.page(ui));
            });
        });
        self.dialogs(&ctx, &args);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.values);
        eframe::set_value(storage, NICKNAMES_KEY, &self.nicknames);
    }

    // Otherwise pages reopen at their last scroll position.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn all_opts() -> impl Iterator<Item = &'static Opt> {
        TABS.iter().flat_map(|t| t.sections).flat_map(|s| s.opts)
    }

    fn scrcpy() -> PathBuf {
        let scrcpy = find_scrcpy();
        check(&scrcpy, &[]).expect("this test needs scrcpy.exe in a parent folder");
        scrcpy
    }

    /// An empty folder.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scrcpy-gui-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn line(pairs: &[(&str, &str)]) -> String {
        let values = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        options::command_line("scrcpy", &options::args(TABS, &values))
    }

    #[test]
    fn default_command() {
        let args = options::args(TABS, &options::defaults());
        let mut got: Vec<_> = args.iter().map(String::as_str).collect();
        got.sort();
        assert_eq!(got, ["--max-fps=60", "--max-size=1920", "--stay-awake", "--video-bit-rate=16M", "--video-codec=h264"]);
        assert_eq!(check(&scrcpy(), &args), Ok(vec![]));
    }

    #[test]
    fn every_scrcpy_option_is_in_the_gui() {
        let help = command(&scrcpy(), CREATE_NO_WINDOW).arg("--help").output().unwrap().stdout;
        let help = String::from_utf8_lossy(&help).into_owned();
        let known: BTreeSet<_> = help
            .lines()
            .take_while(|l| *l != "Shortcuts:")
            .filter(|l| l.starts_with("    -"))
            .filter_map(|l| l.split("--").nth(1))
            .map(|l| l.split(['=', '[']).next().unwrap().trim())
            // --v4l2-* only exist on Linux; the other two are not launch options.
            .filter(|f| !["help", "version", "v4l2-sink", "v4l2-buffer"].contains(f))
            .collect();
        assert!(known.len() > 90, "could not parse --help");
        let ours: Vec<_> = all_opts().map(|o| o.flag).collect();
        assert_eq!(ours.iter().copied().collect::<BTreeSet<_>>(), known);
        assert_eq!(ours.len(), known.len(), "duplicate option");
    }

    #[test]
    fn scrcpy_understands_every_listed_value() {
        let scrcpy = &scrcpy();
        std::thread::scope(|scope| {
            for chunk in all_opts().collect::<Vec<_>>().chunks(12) {
                let chunk = chunk.to_vec();
                scope.spawn(move || {
                    for opt in chunk {
                        let values: Vec<&str> = match opt.kind {
                            Kind::Text { presets, .. } | Kind::OptText { presets, .. } => presets.to_vec(),
                            Kind::Choice { values, .. } => values.iter().map(|v| v.0).collect(),
                            _ => continue,
                        };
                        for value in values {
                            // Needing another option is fine here, a value that cannot be parsed is not.
                            let errors = check(scrcpy, &[format!("--{}={value}", opt.flag)]).err().unwrap_or_default().join("\n");
                            for bad in ["Unsupported", "nvalid", "Could not parse", "expected", "Unexpected"] {
                                assert!(!errors.contains(bad), "--{}={value}: {errors}", opt.flag);
                            }
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn every_tab_has_common_and_advanced_options() {
        for flag in options::COMMON {
            assert!(all_opts().any(|o| o.flag == *flag), "unknown option {flag}");
        }
        for tab in TABS {
            for advanced in [false, true] {
                assert!(tab.sections.iter().any(|s| s.opts(advanced).next().is_some()), "{} advanced={advanced}", tab.title);
            }
        }
    }

    #[test]
    fn every_click_toggles_advanced_settings() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        // Do not start a real adb.
        app.scrcpy = "missing/scrcpy.exe".into();
        let mut frame = eframe::Frame::_new_kittest();
        let mut time = 0.0;
        // Runs one frame, returns where the header is and whether it is open.
        let mut run = |app: &mut App, events: Vec<egui::Event>| {
            time += 0.05;
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 3000.0)));
            let input = egui::RawInput { screen_rect, time: Some(time), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            output.textures_delta.clear();
            let nodes = output.platform_output.accesskit_update.unwrap().nodes;
            let (_, node) = nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Advanced settings"))).unwrap();
            let bounds = node.bounds().unwrap();
            (egui::pos2(bounds.x0 as f32 + 40.0, (bounds.y0 + bounds.y1) as f32 / 2.0), node.is_expanded().unwrap())
        };
        for tab in 0..TABS.len() {
            app.tab = tab;
            run(&mut app, vec![]);
            let (pos, mut open) = run(&mut app, vec![]);
            for i in 0..10 {
                let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                run(&mut app, vec![egui::Event::PointerMoved(pos)]);
                run(&mut app, vec![button(true)]);
                run(&mut app, vec![button(false)]);
                let (_, now) = run(&mut app, vec![]);
                assert_ne!(now, open, "{} click {i}", TABS[tab].title);
                open = now;
            }
        }
    }

    #[test]
    fn check_reports_conflicts() {
        let errors = check(&scrcpy(), &["--otg".into(), "--stay-awake".into()]).unwrap_err();
        assert_eq!(errors, ["OTG mode: could not stay awake"]);
        assert!(check(Path::new("missing.exe"), &[]).is_err());
    }

    #[test]
    fn command_lines() {
        assert_eq!(line(&[("new-display", ""), ("flex-display", ""), ("start-app", "+?vlc")]), "scrcpy --start-app=+?vlc --new-display --flex-display");
        // Options of a section that does not apply are left out, as are blank texts.
        assert_eq!(line(&[("flex-display", ""), ("camera-id", "0"), ("max-size", " ")]), "scrcpy");
        assert_eq!(line(&[("video-source", "camera"), ("camera-size", "1920x1080")]), "scrcpy --video-source=camera --camera-size=1920x1080");
        // A smoothing delay does not work with hardware decoding, unless the user insists.
        assert_eq!(line(&[("video-buffer", "50")]), "scrcpy --video-buffer=50 --hwdec=disabled");
        assert_eq!(line(&[("video-buffer", "0")]), "scrcpy --video-buffer=0");
        assert_eq!(line(&[("video-buffer", "50"), ("hwdec", "d3d11va")]), "scrcpy --video-buffer=50 --hwdec=d3d11va");
        assert_eq!(line(&[("window-title", "My phone & me")]), "scrcpy \"--window-title=My phone & me\"");
        // PowerShell replaces $5 and `t in a quoted text, and a backslash before the last quote would escape it.
        assert_eq!(line(&[("window-title", "Cost $5 \"x\" `t “y”")]), r#"scrcpy "--window-title=Cost `$5 \`"x\`" ``t `“y`”""#);
        assert_eq!(line(&[("push-target", r"C:\my dir\")]), r#"scrcpy "--push-target=C:\my dir\\""#);
    }

    #[test]
    fn simple_choices_never_conflict() {
        // Turning on any of these on top of the default settings must give a valid command.
        for pairs in [
            &[("otg", "")][..],
            &[("no-control", "")],
            &[("video-buffer", "50"), ("video-codec", "av1")],
            &[("otg", ""), ("video-buffer", "50")],
            &[("no-video", ""), ("video-buffer", "50")],
            &[("no-control", ""), ("new-display", ""), ("flex-display", "")],
            &[("video-source", "camera")],
            &[("video-source", "camera"), ("camera-size", "1920x1080"), ("new-display", ""), ("flex-display", "")],
            &[("serial", "abc"), ("select-usb", ""), ("select-tcpip", ""), ("tcpip", "10.0.0.2")],
            &[("otg", ""), ("record", "a.mp4"), ("turn-screen-off", ""), ("start-app", "x"), ("no-control", "")],
        ] {
            let mut values = options::defaults();
            values.extend(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            let args = options::args(TABS, &values);
            assert!(check(&scrcpy(), &args).is_ok(), "{args:?}: {:?}", check(&scrcpy(), &args));
        }
        for (name, _, settings) in QUALITY {
            let args: Vec<_> = settings.iter().map(|(k, v)| format!("--{k}={v}")).collect();
            assert!(check(&scrcpy(), &args).is_ok(), "{name}");
        }
        assert!(QUALITY.iter().any(|q| q.2.iter().all(|(k, v)| options::defaults().get(*k).is_some_and(|d| d == v))), "defaults match no quality");
    }

    #[test]
    fn recommended_bit_rates() {
        let rate = |size: &str, fps: &str, format: &str| {
            let values = [("max-size", size), ("max-fps", fps), ("video-codec", format)].map(|(k, v)| (k.to_owned(), v.to_owned())).into();
            options::recommended_bit_rate(&values)
        };
        assert_eq!(options::recommended_bit_rate(&options::defaults()).as_ref(), options::defaults().get("video-bit-rate"));
        for (size, fps, format, expected) in [
            ("1280", "30", "h264", "4M"), ("0", "60", "h264", "32M"), ("", "", "", "32M"), ("1920", "60", "h265", "10M"),
            ("1920", "60", "av1", "8M"), ("1920", "120", "av1", "16M"), ("1", "60", "av1", "1M"), ("99999", "60", "h264", "100M"),
        ] {
            assert_eq!(rate(size, fps, format).as_deref(), Some(expected), "{size} {fps} {format}");
        }
        for invalid in ["abc", "-5", "nan", "inf"] {
            assert_eq!(rate(invalid, "60", "h264"), None);
        }
    }

    #[test]
    fn errors_lead_to_their_settings() {
        let args = ["--render-fit=stretched", "--camera-id=0", "--video-source=camera", "--camera-facing=front"].map(String::from);
        let places = |args: &[String]| -> Vec<_> {
            let objection = object(&scrcpy(), args, check(&scrcpy(), args).unwrap_err());
            objection.places.iter().map(|(tab, opt)| (TABS[*tab].title, opt.flag)).collect()
        };
        assert_eq!(places(&args), [("Camera", "camera-facing"), ("Camera", "camera-id")]);
        // This message does not name the option.
        assert_eq!(places(&["--max-fps=60".into(), "--max-size=abc".into()]), [("Picture", "max-size")]);
    }

    #[test]
    fn status_follows_the_connected_phones() {
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx));
        app.detected_at = Some(Instant::now());
        let phone = |serial: &str, state: &str| Device { serial: serial.into(), name: "Pixel 9".into(), state: state.into() };
        app.devices = Ok(vec![phone("a", "unauthorized")]);
        assert!(app.status().1);
        app.devices = Ok(vec![phone("a", "device")]);
        assert_eq!(app.status(), ("Pixel 9 is ready.".into(), false));
        app.devices = Ok(vec![phone("a", "device"), phone("b", "device")]);
        assert_eq!(app.status(), ("Choose a phone on the Start page.".into(), true));
        app.set("serial", "adb-b-x1Y2z3._adb-tls-connect._tcp");
        assert!(app.status().1);
        app.devices = Ok(vec![phone("a", "device"), phone("adb-b-x1Y2z3._adb-tls-connect._tcp", "device")]);
        app.nicknames.insert("b".into(), "Work phone".into());
        assert_eq!(app.status(), ("Work phone (Pixel 9) is ready.".into(), false));
        // The same phone over USB has the same nickname.
        app.devices = Ok(vec![phone("a", "device"), phone("b", "device")]);
        app.set("serial", "b");
        assert_eq!(app.status(), ("Work phone (Pixel 9) is ready.".into(), false));
        app.set("serial", "gone");
        assert!(app.status().1);
    }

    #[test]
    fn a_problem_with_scrcpy_blames_no_settings() {
        let args = options::args(TABS, &options::defaults());
        let missing = Path::new("missing.exe");
        let objection = object(missing, &args, check(missing, &args).unwrap_err());
        assert!(objection.summary.contains("could not start") && objection.message.contains("missing.exe") && objection.places.is_empty());
        // As when this program knows a newer version of scrcpy.
        let errors = check(&scrcpy(), &["--not-an-option".into()]).unwrap_err();
        assert!(errors.len() == 1 && errors[0].contains("unknown option -- not-an-option"), "{errors:?}");
    }

    #[test]
    fn only_the_chosen_phone_is_blamed() {
        let explain = |log: &str| explain(&Finished { code: Some(1), log: log.into() });
        let other = "INFO: ADB device found:\nINFO:     --> (usb)  A  device  X\nINFO:         (usb)  B  unauthorized\nERROR: Decoder error";
        assert!(!explain(other).contains("Allow"));
        assert!(explain("ERROR: Device is unauthorized:\nERROR:     --> (usb)  B  unauthorized").contains("Allow"));
    }

    #[test]
    fn recordings_are_not_replaced_without_asking() {
        let dir = folder("record");
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        app.scrcpy = dir.join("missing-scrcpy.exe");
        // A name without a folder is next to scrcpy.
        for name in ["a.mp4".to_owned(), dir.join("b.mp4").display().to_string()] {
            let args = [format!("--record={name}")];
            let file = dir.join(&name);
            app.start(&ctx, &args);
            assert_eq!((app.running.len(), app.confirm_replace), (1, false), "new file");
            app.start(&ctx, &args);
            assert!(app.running.len() == 1 && app.problem.take().is_some(), "started twice before the file exists");
            app.running.clear();

            let recording = fs::File::create(&file).unwrap();
            app.start(&ctx, &args);
            assert!(app.running.is_empty() && !app.confirm_replace && app.problem.take().is_some(), "file in use");
            drop(recording);
            app.start(&ctx, &args);
            assert!(app.running.is_empty() && std::mem::take(&mut app.confirm_replace), "file exists");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mirroring_is_reported() {
        let dir = folder("feedback");
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        app.scrcpy = "missing/scrcpy.exe".into();
        let mirror = |app: &mut App| {
            let (tx, finished) = channel();
            let (record_file, log) = (Some(dir.join("a.mp4")), dir.join("log"));
            fs::write(&log, "INFO: Renderer: direct3d11\n").unwrap();
            app.running.push(Mirroring { finished, record_file, log: log.clone(), since: Instant::now(), shown: false });
            (tx, log)
        };
        let (tx, log) = mirror(&mut app);
        app.poll(&ctx, &[]);
        assert!(app.status().0.starts_with("Starting"));
        fs::write(&log, "INFO: Renderer: direct3d11\nINFO: Texture: 896x1920\n").unwrap();
        app.poll(&ctx, &[]);
        assert!(app.status().0.starts_with("Mirroring is on"));
        tx.send(Finished { code: Some(0), log: "INFO: Recording complete to mp4 file: a.mp4".into() }).unwrap();
        app.poll(&ctx, &[]);
        assert!(app.running.is_empty() && app.problem.is_none() && app.saved.take().is_some());

        // Without a picture there is no such message.
        let (tx, _) = mirror(&mut app);
        app.running[0].since = Instant::now().checked_sub(STARTING * 2).unwrap();
        app.poll(&ctx, &[]);
        assert!(!app.starting());
        tx.send(Finished { code: Some(1), log: "ERROR: Recording failed to a.mp4".into() }).unwrap();
        app.poll(&ctx, &[]);
        assert!(app.saved.is_none() && app.problem.is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_one_window() {
        let dir = folder("lock");
        let first = lock(&dir).unwrap();
        assert!(matches!(lock(&dir), Err(fs::TryLockError::WouldBlock)));
        drop(first);
        drop(lock(&dir).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn adb_stays_off_when_an_option_stops_it() {
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        app.scrcpy = "missing/scrcpy.exe".into();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        let long_ago = Instant::now().checked_sub(DETECT_EVERY * 2);
        for (flag, looks) in [("stay-awake", true), ("otg", false), ("kill-adb-on-close", false)] {
            app.values = [(flag.to_owned(), String::new())].into();
            (app.detecting, app.detected_at) = (None, long_ago);
            app.poll(&ctx, &[]);
            assert_eq!(app.detecting.is_some(), looks, "{flag}");
            // The Detect button.
            (app.detecting, app.detected_at) = (None, None);
            app.poll(&ctx, &[]);
            assert!(app.detecting.is_some(), "{flag}");
        }
    }

    #[test]
    fn app_list() {
        let output = "[server] INFO: List of apps:\n * Settings                       com.android.settings\n - My Player                      org.videolan.vlc\n - An Application With A Very Long Name\n                                  com.example.longname\n";
        let expected = [("An Application With A Very Long Name", "com.example.longname"), ("My Player", "org.videolan.vlc"), ("Settings", "com.android.settings")];
        assert_eq!(parse_apps(output), expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn device_list() {
        let output = "* daemon started successfully\nList of devices attached\n\
            0123abc                device product:x model:Pixel_9 device:y\n10.0.0.2:5555\tunauthorized\n\
            adb-0123456789AB-CDdefg (2)._adb-tls-connect._tcp device product:blazer model:Pixel_10_Pro device:blazer transport_id:3\n\n";
        let expected = [("0123abc", "Pixel 9", "device"), ("10.0.0.2:5555", "Phone", "unauthorized"), ("adb-0123456789AB-CDdefg (2)._adb-tls-connect._tcp", "Pixel 10 Pro", "device")];
        assert_eq!(parse_devices(output), expected.map(|(serial, name, state)| Device { serial: serial.into(), name: name.into(), state: state.into() }));
    }
}
