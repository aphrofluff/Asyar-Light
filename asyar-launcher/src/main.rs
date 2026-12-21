//! Asyar Light: a native launcher for apps, math and currency conversion.
//!
//! One process, one window drawn by Slint's software renderer, no web engine.
//! The window is created on first use and hidden, never destroyed, between uses.

#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Asyar Light currently supports Windows only.");

mod apps;
mod calc;
mod hotkey;
mod logger;
mod search;
mod settings;
mod win;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use asyar_calculator::CalcKind;

use crate::apps::AppEntry;
use crate::calc::Calculator;
use crate::search::{Command, Item, Notice, Usage};
use crate::settings::{CurrencyEntry, Settings, ThemeChoice, NUMBER_FORMATS};

slint::include_modules!();

/// How long the first show waits for the event loop to create the native
/// window before going ahead without styling it.
const NATIVE_WINDOW_WAIT: Duration = Duration::from_secs(2);
const RESCAN_AFTER: Duration = Duration::from_secs(10 * 60);
/// Focus changes this soon after showing come from Windows settling the
/// foreground window, not from the user clicking away.
const FOCUS_GRACE: Duration = Duration::from_millis(400);

// Code points shared by Segoe Fluent Icons and Segoe MDL2 Assets.
const GLYPH_APP: &str = "\u{E71D}";
const GLYPH_CALC: &str = "\u{E8EF}";
const GLYPH_CONVERT: &str = "\u{E8AB}";
const GLYPH_DATE: &str = "\u{E787}";
const GLYPH_TIME: &str = "\u{E823}";
const GLYPH_COLOR: &str = "\u{E790}";
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_QUIT: &str = "\u{E7E8}";
const GLYPH_SCAN: &str = "\u{E895}";
const GLYPH_WARNING: &str = "\u{E7BA}";

const HOTKEY_HELP: &str = "Shows and hides Asyar Light from anywhere";
const CURRENCY_HELP: &str = "Used for amounts without a target, such as 50 eur";

/// The parts of the list, in the order they appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Notice,
    Calculator,
    Recent,
    Results,
}

fn section_of(item: &Item, at_home: bool) -> Section {
    match item {
        Item::Notice(_) => Section::Notice,
        Item::Calc(_) => Section::Calculator,
        _ if at_home => Section::Recent,
        _ => Section::Results,
    }
}

/// Calculator answers and notices take a taller row than apps and commands.
fn is_tall(item: &Item) -> bool {
    matches!(item, Item::Calc(_) | Item::Notice(_))
}

/// The section label over each of the `count` rows from `offset`: the
/// section's name on the first row shown, empty on the rows that continue
/// it. Each is named for what it holds; results add how many there are,
/// on screen or not.
pub fn section_labels(items: &[Item], offset: usize, count: usize, at_home: bool) -> Vec<String> {
    let results = items
        .iter()
        .filter(|item| section_of(item, at_home) == Section::Results)
        .count();
    let mut previous = None;
    items
        .iter()
        .skip(offset)
        .take(count)
        .map(|item| {
            let section = section_of(item, at_home);
            let label = match section {
                _ if previous == Some(section) => String::new(),
                Section::Notice => "Needs attention".to_string(),
                Section::Calculator => "Calculator".to_string(),
                Section::Recent => "Recent".to_string(),
                Section::Results => format!("Results \u{00B7} {results}"),
            };
            previous = Some(section);
            label
        })
        .collect()
}

/// The heights the list is built from, in logical pixels. They come from the
/// UI's own metrics, so the paging below always agrees with what is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListMetrics {
    /// Maximum number of results visible at once.
    pub max_rows: usize,
    /// Height available to rows and their section labels.
    pub room: f32,
    pub row: f32,
    pub tall_row: f32,
    pub header: f32,
}

/// What the list shows from a given scroll position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Rows that fit completely. Paging and the selection work in these.
    pub whole: usize,
    /// Rows to draw: the whole ones, plus one more that the footer cuts off
    /// when there is space left over and more of the list below.
    pub drawn: usize,
}

/// Space left under the last whole row has to be more than this before the
/// next row is drawn into it. Less would show a sliver of padding, not a row.
const SLIVER: f32 = 8.0;

/// Lays out rows from `offset` within the pixel budget and result limit.
pub fn page_at(items: &[Item], offset: usize, at_home: bool, m: ListMetrics) -> Page {
    let mut used = 0.0;
    let mut previous = None;
    let mut whole = 0;
    for item in items.iter().skip(offset).take(m.max_rows) {
        let section = section_of(item, at_home);
        let label = if previous == Some(section) {
            0.0
        } else {
            m.header
        };
        let height = label + if is_tall(item) { m.tall_row } else { m.row };
        // Half a pixel of slack for rounding; always show at least one row.
        if whole > 0 && used + height > m.room + 0.5 {
            // The usual mixes of rows fill the list exactly. One that does
            // not shows the top of the next row instead of a blank band.
            let drawn = whole + usize::from(m.room - used > SLIVER);
            return Page { whole, drawn };
        }
        used += height;
        whole += 1;
        previous = Some(section);
    }
    Page {
        whole,
        drawn: whole,
    }
}

/// How many items, starting at `offset`, fit the list completely.
pub fn rows_that_fit(items: &[Item], offset: usize, at_home: bool, m: ListMetrics) -> usize {
    page_at(items, offset, at_home, m).whole
}

/// The first offset from which the rest of the list fits. Scrolling any
/// further would only open a gap under the last row.
pub fn last_page_offset(items: &[Item], at_home: bool, m: ListMetrics) -> usize {
    // Earlier pages cannot reach the end, even if every row fits by height.
    (items.len().saturating_sub(m.max_rows)..items.len())
        .find(|&offset| offset + rows_that_fit(items, offset, at_home, m) >= items.len())
        .unwrap_or(0)
}

/// Keeps `selected` among the rows that fit from `offset`.
pub fn scroll_offset(
    offset: usize,
    selected: usize,
    items: &[Item],
    at_home: bool,
    m: ListMetrics,
) -> usize {
    let last = last_page_offset(items, at_home, m);
    // The selected row itself takes one of the available slots.
    let first = selected.saturating_sub(m.max_rows.saturating_sub(1));
    let mut offset = offset.clamp(first, selected);
    while offset < last && selected >= offset + rows_that_fit(items, offset, at_home, m) {
        offset += 1;
    }
    offset.min(last)
}

/// The scroll thumb: how much of the list is on screen, by height, and how
/// far down it is. Both run from 0 to 1; a list that fits is `(1.0, 0.0)`.
pub fn scroll_thumb(items: &[Item], offset: usize, at_home: bool, m: ListMetrics) -> (f32, f32) {
    let mut total = 0.0;
    let mut previous = None;
    for item in items {
        let section = section_of(item, at_home);
        if previous != Some(section) {
            total += m.header;
        }
        total += if is_tall(item) { m.tall_row } else { m.row };
        previous = Some(section);
    }
    let last = last_page_offset(items, at_home, m);
    if last == 0 {
        return (1.0, 0.0);
    }
    (
        (m.room / total).min(m.max_rows as f32 / items.len() as f32),
        offset.min(last) as f32 / last as f32,
    )
}

/// What the list says when a search finds nothing, or apps are still being
/// found.
#[derive(Debug, PartialEq)]
pub struct Note {
    pub glyph: &'static str,
    pub title: String,
    pub detail: &'static str,
}

/// The message for an empty list, or `None` when nothing has been typed and
/// there is simply no history yet: then the list shows things to try.
pub fn empty_note(query: &str, still_scanning: bool) -> Option<Note> {
    if still_scanning {
        Some(Note {
            glyph: GLYPH_SCAN,
            title: "Finding your apps\u{2026}".into(),
            detail: "This only takes a moment",
        })
    } else if query.is_empty() {
        None
    } else {
        Some(Note {
            // The search field above already shows a magnifier.
            glyph: "",
            title: format!("No results for \u{201C}{query}\u{201D}"),
            detail: "Try an app name, or a calculation such as 15% of 80",
        })
    }
}

fn answer_glyph(kind: CalcKind) -> &'static str {
    match kind {
        CalcKind::Unit | CalcKind::Currency => GLYPH_CONVERT,
        CalcKind::Date => GLYPH_DATE,
        CalcKind::Time => GLYPH_TIME,
        CalcKind::Color => GLYPH_COLOR,
        CalcKind::Math | CalcKind::Base | CalcKind::Percent | CalcKind::Ratio => GLYPH_CALC,
    }
}

/// The two supporting lines of a calculator answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerLines {
    /// What was asked, as the calculator read it: `120 USD to EUR`.
    pub expression: String,
    /// Anything the answer adds beyond the question: `Rates updated 5 h ago`.
    /// Empty when there is nothing to add.
    pub meta: String,
}

/// Splits a calculator's detail line into the question and what is new.
///
/// The detail usually begins by echoing the question in tidier form and may
/// go on, after a middle dot, to say more. The echo belongs above the answer
/// and is not worth repeating under it; the rest is. When the detail is not
/// an echo at all (a resolved date, say), the question is the query as typed
/// and the whole detail is the addition.
pub fn answer_lines(query: &str, kind: CalcKind, detail: &str) -> AnswerLines {
    let same = |a: &str, b: &str| {
        let tidy = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        tidy(a) == tidy(b)
    };
    let (head, tail) = detail.split_once(" \u{00B7} ").unwrap_or((detail, ""));
    let (expression, meta) = if same(head, query) {
        (head, tail)
    } else {
        (query.trim(), detail)
    };
    AnswerLines {
        expression: written_by_hand(kind, expression),
        meta: capitalized(meta),
    }
}

/// Typed arithmetic is shown the way it is written by hand: `128 * 4.5`
/// becomes `128 × 4.5`. Powers (`2 ** 8`) are left alone.
fn written_by_hand(kind: CalcKind, expression: &str) -> String {
    if kind != CalcKind::Math {
        return expression.to_string();
    }
    let chars: Vec<char> = expression.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let power = (i > 0 && chars[i - 1] == '*') || chars.get(i + 1) == Some(&'*');
            if c == '*' && !power {
                '\u{00D7}'
            } else {
                c
            }
        })
        .collect()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Splits an answer into its number and its unit so the two can be set in
/// different voices: `109.32 EUR` is `109.32` and `EUR`. Anything that is
/// not a plain number followed by a word (a date, `5 ft 2 in`, `0xFF`) is
/// left whole.
pub fn split_unit(value: &str) -> (&str, &str) {
    let numeric = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | ':' | '-' | '+' | ' ');
    let end = value.find(|c| !numeric(c)).unwrap_or(value.len());
    let (number, unit) = (value[..end].trim_end(), &value[end..]);
    let spaced = number.len() < end;
    let plain = number.ends_with(|c: char| c.is_ascii_digit())
        && !unit.is_empty()
        && !unit.contains(|c: char| c.is_ascii_digit());
    if spaced && plain {
        (number, unit)
    } else {
        (value, "")
    }
}

pub fn move_selection(selected: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (selected as isize + delta).clamp(0, len as isize - 1) as usize
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// Each app's rows share an empty model while its icon loads, then the same
/// model with one image. A late completion only reaches rows still showing
/// that app, even if the user has scrolled or changed the query.
struct IconCache {
    by_id: HashMap<String, Rc<VecModel<Image>>>,
    requests: mpsc::Sender<(String, u32)>,
}

impl IconCache {
    fn request(&mut self, id: &str, size: u32) -> ModelRc<Image> {
        if let Some(icon) = self.by_id.get(id) {
            return icon.clone().into();
        }
        let icon = Rc::new(VecModel::default());
        self.by_id.insert(id.to_owned(), icon.clone());
        let _ = self.requests.send((id.to_owned(), size));
        icon.into()
    }

    fn complete(&self, id: &str, pixels: apps::IconPixels) {
        // A rescan may have dropped the app while the worker was busy.
        if let Some(icon) = self.by_id.get(id) {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &pixels.rgba,
                pixels.width,
                pixels.height,
            );
            icon.set_vec(vec![Image::from_rgba8_premultiplied(buffer)]);
        }
    }
}

struct App {
    ui: AppWindow,
    profile: String,
    data_dir: PathBuf,
    settings: Settings,
    usage: HashMap<String, Usage>,
    apps: Vec<AppEntry>,
    scanned_at: Option<Instant>,
    scanning: bool,
    items: Vec<Item>,
    offset: usize,
    selected: usize,
    /// The user has moved the selection or the list since the last search.
    moved: bool,
    icons: IconCache,
    calc: Calculator,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    visible: bool,
    shown_at: Option<Instant>,
    /// When the first show was asked for, while it waits for the native window.
    show_requested_at: Option<Instant>,
    /// The screen the window was last shown on and its top-left corner there.
    home: Option<(win::WorkArea, (i32, i32))>,
    recording: bool,
    /// Modifier keys held down while a hotkey is being recorded.
    held: Vec<&'static str>,
    dark: bool,
    /// A short-lived message for the footer, such as "Copied 576".
    status: Option<(Tone, String)>,
    _tray: Option<TrayIcon>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` against the app state on the UI thread. If the state is already
/// borrowed (a Slint call re-entered us), the call is retried on the next
/// event-loop turn instead of panicking.
fn run(f: impl FnOnce(&mut App) + 'static) {
    let f = Rc::new(RefCell::new(Some(f)));
    let retry = Rc::clone(&f);
    let done = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => {
            if let (Some(app), Some(f)) = (guard.as_mut(), f.borrow_mut().take()) {
                f(app);
            }
            true
        }
        Err(_) => false,
    });
    if !done {
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(f) = retry.borrow_mut().take() {
                run(f);
            }
        });
    }
}

/// Like [`run`], callable from any thread.
fn run_from_any_thread(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || run(f));
}

impl App {
    fn usage_path(&self) -> PathBuf {
        self.data_dir.join("usage.json")
    }

    fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save(&self.settings_path()) {
            log::warn!("could not save settings: {e}");
        }
    }

    fn apply_theme(&mut self) {
        self.dark = match self.settings.theme {
            ThemeChoice::System => win::system_prefers_dark(),
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
        };
        self.ui.invoke_apply_theme(self.dark);
        let dark = self.dark;
        let border = self.ui.global::<Theme>().get_line_strong();
        let border = (border.red(), border.green(), border.blue());
        self.ui.window().with_winit_window(|w| {
            if let Some(hwnd) = win::hwnd_of(w) {
                win::keep_as_launcher_popup(hwnd);
                win::style_window(hwnd, dark, border);
            }
        });
    }

    fn width(&self) -> f32 {
        self.ui.global::<Metrics>().get_width()
    }

    /// Sizes the window to exactly what it shows, and keeps it on the screen.
    /// The layout in `app.slint` is the only place that knows how tall
    /// things are.
    fn fit(&self) {
        let mut height = self.ui.get_wanted_height();
        let window = self.ui.window();
        if let Some((area, _)) = self.home {
            // Settings scroll rather than run past the edge of a short screen.
            height = height.min(area.height as f32 / area.scale);
        }
        window.set_size(slint::LogicalSize::new(self.width(), height));
        if let Some((area, (x, y))) = self.home {
            let y = win::keep_on_screen(area, y, height);
            if window.position() != slint::PhysicalPosition::new(x, y) {
                window.set_position(slint::PhysicalPosition::new(x, y));
            }
        }
    }

    /// Nothing typed: show only the search bar.
    fn at_home(&self) -> bool {
        self.ui.get_query().trim().is_empty()
    }

    fn list_metrics(&self) -> ListMetrics {
        let metrics = self.ui.global::<Metrics>();
        ListMetrics {
            max_rows: 5,
            room: metrics.get_body() - 2.0 * metrics.get_inset(),
            row: metrics.get_row(),
            tall_row: metrics.get_tall_row(),
            header: metrics.get_header(),
        }
    }

    /// How many rows are on screen from the current scroll position.
    fn page(&self) -> usize {
        rows_that_fit(
            &self.items,
            self.offset,
            self.at_home(),
            self.list_metrics(),
        )
    }

    fn toggle(&mut self) {
        if self.visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn show(&mut self) {
        if self.visible {
            self.focus();
            return;
        }
        // The event loop creates the native window, hidden, on its first
        // turn. Showing before that would put an unstyled window on screen:
        // no themed border, and still an ordinary app window that a tiling
        // window manager would grab. Wait the few milliseconds it takes.
        let has_native_window = self.ui.window().with_winit_window(|_| ()).is_some();
        let waited = *self.show_requested_at.get_or_insert_with(Instant::now);
        if !has_native_window && waited.elapsed() < NATIVE_WINDOW_WAIT {
            slint::Timer::single_shot(Duration::from_millis(2), || run(|app| app.show()));
            return;
        }
        self.show_requested_at = None;
        self.apply_theme();
        self.show_hotkey_keys();
        self.status = None;
        self.ui.set_settings_open(false);
        self.ui.set_query(SharedString::new());
        self.home = win::work_area_under_cursor()
            .map(|area| (area, win::launcher_origin(area, self.width())));
        if let Some((_, (x, y))) = self.home {
            self.ui
                .window()
                .set_position(slint::PhysicalPosition::new(x, y));
        }
        self.update_results("");
        if let Err(e) = self.ui.show() {
            log::error!("could not show the window: {e}");
            return;
        }
        self.visible = true;
        self.shown_at = Some(Instant::now());
        self.focus();
        if self.scanned_at.is_none_or(|t| t.elapsed() > RESCAN_AFTER) {
            self.start_scan();
        }
    }

    fn focus(&self) {
        self.ui.window().with_winit_window(|w| {
            w.focus_window();
            if let Some(hwnd) = win::hwnd_of(w) {
                win::bring_to_front(hwnd);
            }
        });
        self.ui.invoke_focus_search();
    }

    fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        if self.recording {
            self.stop_recording(None);
        }
        let _ = self.ui.hide();
        self.ui.set_settings_open(false);
        self.ui.set_query(SharedString::new());
        self.items.clear();
        self.ui.set_rows(ModelRc::default());
    }

    fn on_focus_lost(&mut self) {
        if !self.visible {
            return;
        }
        if self.shown_at.is_some_and(|t| t.elapsed() < FOCUS_GRACE) {
            log::info!("ignored a focus loss right after showing");
            return;
        }
        self.hide();
    }

    fn update_results(&mut self, query: &str) {
        self.items = if query.trim().is_empty() {
            Vec::new()
        } else {
            let calc = self.calc.evaluate(query);
            search::search(query, &self.apps, &self.usage, calc, now_secs())
        };
        self.offset = 0;
        // The notice leads the list, but Enter still opens the first app.
        let leads_with_notice = matches!(self.items.first(), Some(Item::Notice(_)));
        self.selected = usize::from(leads_with_notice && self.items.len() > 1);
        self.moved = false;
        self.status = None;
        self.render();
    }

    fn icon_size(&self) -> u32 {
        let logical = self.ui.global::<Metrics>().get_icon();
        (logical * self.ui.window().scale_factor())
            .round()
            .max(logical) as u32
    }

    fn render(&mut self) {
        let query = self.ui.get_query().trim().to_string();
        let at_home = query.is_empty();
        let metrics = self.list_metrics();
        let page = page_at(&self.items, self.offset, at_home, metrics);
        let size = self.icon_size();
        let labels = section_labels(&self.items, self.offset, page.drawn, at_home);
        let visible = &self.items[self.offset..self.offset + page.drawn];
        let mut rows = Vec::with_capacity(page.drawn.max(1));
        for (item, label) in visible.iter().zip(labels) {
            let mut row = Row {
                header: label.into(),
                ..Row::default()
            };
            match item {
                Item::App { id, name } => {
                    row.title = name.into();
                    row.icon = self.icons.request(id, size);
                    row.glyph = GLYPH_APP.into();
                }
                Item::Calc(r) => {
                    let (number, unit) = split_unit(&r.value);
                    let lines = answer_lines(&query, r.kind, &r.detail);
                    // With the list to itself an answer is drawn large, with
                    // the question over it. Among results it stays compact.
                    row.kind = if self.items.len() == 1 {
                        RowKind::Hero
                    } else {
                        RowKind::Answer
                    };
                    row.title = number.into();
                    row.unit = unit.into();
                    row.expression = lines.expression.into();
                    row.subtitle = lines.meta.into();
                    row.glyph = answer_glyph(r.kind).into();
                }
                Item::Command(c) => {
                    row.title = c.title().into();
                    row.tag = "Command".into();
                    row.glyph = if *c == Command::Quit {
                        GLYPH_QUIT.into()
                    } else {
                        GLYPH_SETTINGS.into()
                    };
                }
                Item::Notice(Notice::HotkeyTaken) => {
                    row.kind = RowKind::Notice;
                    row.title = "Hotkey not active".into();
                    row.subtitle = format!("Another app uses {}", self.settings.hotkey).into();
                    row.tag = "Change hotkey".into();
                    row.glyph = GLYPH_WARNING.into();
                }
            }
            rows.push(row);
        }
        if rows.is_empty() && !at_home {
            rows.push(
                match empty_note(&query, self.scanning && self.apps.is_empty()) {
                    Some(note) => Row {
                        kind: RowKind::Note,
                        title: note.title.into(),
                        subtitle: note.detail.into(),
                        glyph: note.glyph.into(),
                        ..Row::default()
                    },
                    None => Row {
                        kind: RowKind::Welcome,
                        ..Row::default()
                    },
                },
            );
        }
        let hint = match self.items.get(self.selected) {
            Some(Item::Calc(_)) => "Copy answer",
            Some(Item::App { .. }) => "Open app",
            Some(Item::Command(Command::Settings)) => "Open settings",
            Some(Item::Command(Command::Quit)) => "Quit",
            Some(Item::Notice(Notice::HotkeyTaken)) => "Change hotkey",
            None => "",
        };
        let (tone, status) = self
            .status
            .clone()
            .unwrap_or((Tone::Neutral, String::new()));
        let selected = if self.items.is_empty() {
            -1
        } else {
            (self.selected - self.offset) as i32
        };
        let (share, position) = scroll_thumb(&self.items, self.offset, at_home, metrics);
        let ui_metrics = self.ui.global::<Metrics>();
        let body_height = if at_home {
            0.0
        } else {
            2.0 * ui_metrics.get_inset()
                + rows
                    .iter()
                    .map(|row| {
                        let header = if row.header.is_empty() {
                            0.0
                        } else {
                            metrics.header
                        };
                        header
                            + match row.kind {
                                RowKind::Hero => ui_metrics.get_hero_row(),
                                RowKind::Answer | RowKind::Notice => metrics.tall_row,
                                RowKind::Note => ui_metrics.get_hero_row(),
                                _ => metrics.row,
                            }
                    })
                    .sum::<f32>()
        };
        self.ui.set_search_body_height(body_height);
        self.ui.set_rows(ModelRc::new(VecModel::from(rows)));
        self.ui.set_selected(selected);
        self.ui.set_scroll_share(share);
        self.ui.set_scroll_position(position);
        self.ui.set_status(status.into());
        self.ui.set_status_tone(tone);
        self.ui.set_action_hint(hint.into());
        self.fit();
    }

    fn nav(&mut self, key: &str) {
        let len = self.items.len();
        match key {
            "escape" => {
                if self.ui.get_settings_open() {
                    self.close_settings();
                } else if !self.ui.get_query().is_empty() {
                    self.ui.set_query(SharedString::new());
                    self.update_results("");
                } else {
                    self.hide();
                }
                return;
            }
            "settings" => {
                self.open_settings();
                return;
            }
            "enter" => {
                self.activate(self.selected);
                return;
            }
            "up" => self.selected = move_selection(self.selected, -1, len),
            "down" => self.selected = move_selection(self.selected, 1, len),
            "pageup" => self.selected = move_selection(self.selected, -(self.page() as isize), len),
            "pagedown" => self.selected = move_selection(self.selected, self.page() as isize, len),
            _ => return,
        }
        self.moved = true;
        self.offset = scroll_offset(
            self.offset,
            self.selected,
            &self.items,
            self.at_home(),
            self.list_metrics(),
        );
        self.render();
    }

    fn scrolled(&mut self, delta_y: f32) {
        let step: isize = if delta_y > 0.0 {
            -1
        } else if delta_y < 0.0 {
            1
        } else {
            0
        };
        let last = last_page_offset(&self.items, self.at_home(), self.list_metrics()) as isize;
        self.offset = (self.offset as isize + step).clamp(0, last) as usize;
        // The selection moves with the page rather than scrolling out of sight.
        let bottom = self.offset + self.page().max(1) - 1;
        self.selected = self.selected.clamp(self.offset, bottom);
        self.moved = true;
        self.render();
    }

    fn record_use(&mut self, key: &str) {
        let entry = self.usage.entry(key.to_string()).or_default();
        entry.count += 1;
        entry.last_used = now_secs();
        match serde_json::to_vec(&self.usage) {
            Ok(bytes) => {
                if let Err(e) = settings::write_atomic(&self.usage_path(), &bytes) {
                    log::warn!("could not save usage: {e}");
                }
            }
            Err(e) => log::warn!("could not encode usage: {e}"),
        }
    }

    /// `index` is absolute when called from the keyboard and relative to the
    /// visible rows when called from a click; callers pass the absolute index.
    fn activate(&mut self, index: usize) {
        let Some(item) = self.items.get(index).cloned() else {
            return;
        };
        if let Some(key) = item.usage_key() {
            self.record_use(key);
        }
        match item {
            Item::App { id, name } => match win::launch_app(&id) {
                Ok(()) => self.hide(),
                Err(e) => {
                    log::warn!("could not open {name}: {e}");
                    self.status = Some((Tone::Warn, format!("Could not open {name}")));
                    self.render();
                }
            },
            Item::Calc(result) => match win::set_clipboard_text(&result.value) {
                Ok(()) => {
                    self.status = Some((Tone::Good, format!("Copied {}", result.value)));
                    self.render();
                    slint::Timer::single_shot(Duration::from_millis(450), || run(|app| app.hide()));
                }
                Err(e) => {
                    log::warn!("clipboard: {e}");
                    self.status = Some((Tone::Warn, "Could not copy to the clipboard".into()));
                    self.render();
                }
            },
            Item::Command(Command::Settings) => self.open_settings(),
            Item::Command(Command::Quit) => {
                let _ = slint::quit_event_loop();
            }
            Item::Notice(Notice::HotkeyTaken) => {
                self.open_settings();
                self.start_recording();
            }
        }
    }

    fn start_scan(&mut self) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let spawned = std::thread::Builder::new()
            .name("app-index".into())
            .spawn(|| {
                apps::init_com_for_thread();
                let started = Instant::now();
                let result = apps::enumerate();
                match &result {
                    Ok(list) => {
                        log::info!("indexed {} apps in {:?}", list.len(), started.elapsed())
                    }
                    Err(e) => log::error!("app index failed: {e}"),
                }
                run_from_any_thread(move |app| app.on_scanned(result));
            });
        if spawned.is_err() {
            self.scanning = false;
        }
    }

    fn on_scanned(&mut self, result: Result<Vec<AppEntry>, String>) {
        self.scanning = false;
        self.scanned_at = Some(Instant::now());
        if let Ok(list) = result {
            let known: HashSet<&str> = list.iter().map(|a| a.id.as_str()).collect();
            self.icons.by_id.retain(|id, _| known.contains(id.as_str()));
            self.apps = list;
        }
        if self.visible && !self.ui.get_settings_open() {
            let query = self.ui.get_query().to_string();
            // A fresh list starts from its own first choice. Only a selection
            // the user has moved is put back where they left it.
            let kept = self.moved.then_some((self.offset, self.selected));
            self.update_results(&query);
            if let Some((offset, selected)) = kept.filter(|kept| kept.1 < self.items.len()) {
                self.moved = true;
                self.selected = selected;
                self.offset = scroll_offset(
                    offset,
                    selected,
                    &self.items,
                    self.at_home(),
                    self.list_metrics(),
                );
                self.render();
            }
        }
        if self.ui.get_settings_open() {
            self.ui.set_apps_info(self.apps_info().into());
            self.ui.set_scanning_apps(false);
        }
    }

    fn on_icon(&mut self, id: String, pixels: Option<apps::IconPixels>) {
        if let Some(pixels) = pixels {
            self.icons.complete(&id, pixels);
        }
    }

    fn apps_info(&self) -> String {
        if self.scanning {
            "Scanning the Start menu\u{2026}".to_string()
        } else {
            format!("{} apps from the Start menu", self.apps.len())
        }
    }

    /// Shows the saved hotkey as key caps, wherever the UI shows it.
    fn show_hotkey_keys(&self) {
        let keys: Vec<SharedString> = self
            .settings
            .hotkey
            .split('+')
            .map(|key| key.trim().into())
            .collect();
        self.ui.set_hotkey_keys(ModelRc::new(VecModel::from(keys)));
    }

    /// Shows the saved hotkey in settings, with anything worth saying under it.
    fn show_hotkey(&self, status: &str, tone: Tone) {
        self.show_hotkey_keys();
        self.ui.set_hotkey_status(status.into());
        self.ui.set_hotkey_tone(tone);
    }

    /// Shows the modifiers held while recording, in the order they are written.
    fn show_held(&self) {
        let keys: Vec<SharedString> = hotkey::MODIFIERS
            .iter()
            .filter(|name| self.held.contains(*name))
            .map(|name| (*name).into())
            .collect();
        self.ui
            .set_recording_keys(ModelRc::new(VecModel::from(keys)));
    }

    fn open_settings(&mut self) {
        if self.hotkey.is_some() {
            self.show_hotkey(HOTKEY_HELP, Tone::Neutral);
        } else {
            self.show_hotkey("Not active: used by another app", Tone::Warn);
        }
        let ui = &self.ui;
        ui.set_launch_at_login(win::is_launch_at_login(&self.profile));
        ui.set_theme_index(self.settings.theme.index());
        ui.set_currency(self.settings.currency.as_str().into());
        ui.set_currency_status(CURRENCY_HELP.into());
        ui.set_currency_invalid(false);
        ui.set_number_format_index(self.settings.number_format_index());
        ui.set_rates_info(self.calc.rates_info().into());
        ui.set_updating_rates(self.calc.is_fetching());
        ui.set_apps_info(self.apps_info().into());
        ui.set_scanning_apps(self.scanning);
        ui.set_version(env!("CARGO_PKG_VERSION").into());
        ui.set_settings_open(true);
        self.fit();
    }

    fn close_settings(&mut self) {
        if self.recording {
            self.stop_recording(None);
        }
        self.ui.set_settings_open(false);
        let query = self.ui.get_query().to_string();
        self.update_results(&query);
        self.focus();
    }

    /// Follows the default-currency field as it is typed into. A code is
    /// saved the moment it is complete and known; an unfinished one is
    /// neither saved nor called wrong.
    fn currency_edited(&mut self, typed: &str) {
        let text = settings::currency_text(typed);
        if text != typed {
            self.ui.set_currency(text.as_str().into());
        }
        let entry = settings::currency_entry(&text, |code| self.calc.has_rate(code));
        let problem = match &entry {
            CurrencyEntry::Unknown(code) => Some(format!("No exchange rate for {code}")),
            CurrencyEntry::Incomplete | CurrencyEntry::Known(_) => None,
        };
        self.ui.set_currency_invalid(problem.is_some());
        self.ui
            .set_currency_status(problem.as_deref().unwrap_or(CURRENCY_HELP).into());
        if let CurrencyEntry::Known(code) = entry {
            if code != self.settings.currency {
                self.settings.currency = code;
                self.save_settings();
                self.calc
                    .configure(&self.settings.currency, &self.settings.number_format);
            }
        }
    }

    fn start_recording(&mut self) {
        if let (Some(manager), Some(current)) = (&self.hotkeys, self.hotkey) {
            let _ = manager.unregister(current);
        }
        self.recording = true;
        self.held.clear();
        self.show_held();
        self.ui.set_recording(true);
        self.show_hotkey("Press the new shortcut, or Esc to cancel", Tone::Neutral);
    }

    /// Ends recording, keeping the old hotkey unless `new_label` registers.
    fn stop_recording(&mut self, new_label: Option<String>) {
        self.recording = false;
        self.held.clear();
        self.ui.set_recording(false);
        let Some(manager) = &self.hotkeys else { return };
        let mut status = HOTKEY_HELP.to_string();
        let mut tone = Tone::Neutral;
        let mut registered_new = false;
        if let Some(label) = new_label {
            match hotkey::parse(&label) {
                Some(new_key) if manager.register(new_key).is_ok() => {
                    registered_new = true;
                    self.hotkey = Some(new_key);
                    self.settings.hotkey = label;
                    self.save_settings();
                    status = format!("Saved: {} now opens Asyar Light", self.settings.hotkey);
                }
                _ => {
                    tone = Tone::Warn;
                    status = format!("{label} is already used by another app");
                }
            }
        }
        if !registered_new {
            // Recording unregistered the old hotkey; put it back.
            if let Some(old) = self.hotkey {
                let _ = manager.register(old);
            }
        }
        self.show_hotkey(&status, tone);
    }

    fn hotkey_pressed(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) {
        use slint::platform::Key;
        if text.starts_with(char::from(Key::Escape)) {
            self.stop_recording(None);
            return;
        }
        // A modifier on its own is not a hotkey yet: show it as held and wait.
        if let Some(name) = hotkey::modifier_name(text) {
            if !self.held.contains(&name) {
                self.held.push(name);
                self.show_held();
            }
            return;
        }
        match hotkey::from_key_press(text, ctrl, alt, shift, meta) {
            Some(label) => self.stop_recording(Some(label)),
            None => self.show_hotkey(
                "Include Ctrl, Alt or Win, or use a function key",
                Tone::Warn,
            ),
        }
    }

    fn hotkey_released(&mut self, text: &str) {
        if let Some(name) = hotkey::modifier_name(text) {
            self.held.retain(|held| *held != name);
            self.show_held();
        }
    }
}

fn build_tray() -> Option<TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::with_id("show", "Open Asyar Light", true, None);
    let settings = MenuItem::with_id("settings", "Settings", true, None);
    let quit = MenuItem::with_id("quit", "Quit Asyar Light", true, None);
    menu.append_items(&[&show, &settings, &PredefinedMenuItem::separator(), &quit])
        .ok()?;
    let icon = tray_icon::Icon::from_resource(1, None).ok()?;
    MenuEvent::set_event_handler(Some(|event: MenuEvent| match event.id().0.as_str() {
        "show" => run_from_any_thread(|app| app.show()),
        "settings" => run_from_any_thread(|app| {
            app.show();
            app.open_settings();
        }),
        "quit" => {
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        }
        _ => {}
    }));
    TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            run_from_any_thread(|app| app.show());
        }
    }));
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Asyar Light")
        .with_icon(icon)
        .build()
        .map_err(|e| log::error!("tray icon: {e}"))
        .ok()
}

fn spawn_icon_worker() -> mpsc::Sender<(String, u32)> {
    let (tx, rx) = mpsc::channel::<(String, u32)>();
    let _ = std::thread::Builder::new()
        .name("icons".into())
        .spawn(move || {
            apps::init_com_for_thread();
            for (id, size) in rx {
                let pixels = apps::icon(&id, size);
                run_from_any_thread(move |app| app.on_icon(id, pixels));
            }
        });
    tx
}

fn wire_callbacks(ui: &AppWindow) {
    ui.on_query_edited(|text| {
        let text = text.to_string();
        run(move |app| app.update_results(&text));
    });
    ui.on_nav(|key| {
        let key = key.to_string();
        run(move |app| app.nav(&key));
    });
    ui.on_activate(|row| run(move |app| app.activate(app.offset + row.max(0) as usize)));
    ui.on_scrolled(|delta| run(move |app| app.scrolled(delta)));
    ui.on_start_recording(|| run(|app| app.start_recording()));
    ui.on_stop_recording(|| run(|app| app.stop_recording(None)));
    ui.on_hotkey_pressed(|text, ctrl, alt, shift, meta| {
        let text = text.to_string();
        run(move |app| app.hotkey_pressed(&text, ctrl, alt, shift, meta));
    });
    ui.on_hotkey_released(|text| {
        let text = text.to_string();
        run(move |app| app.hotkey_released(&text));
    });
    ui.on_launch_at_login_toggled(|on| {
        run(move |app| {
            let exe = std::env::current_exe().unwrap_or_default();
            if let Err(e) = win::set_launch_at_login(on, &exe, &app.profile) {
                log::warn!("launch at login: {e}");
                app.ui
                    .set_launch_at_login(win::is_launch_at_login(&app.profile));
            }
        })
    });
    ui.on_theme_picked(|index| {
        run(move |app| {
            app.settings.theme = ThemeChoice::from_index(index);
            app.save_settings();
            app.apply_theme();
        })
    });
    ui.on_currency_edited(|text| {
        let text = text.to_string();
        run(move |app| app.currency_edited(&text))
    });
    ui.on_number_format_picked(|index| {
        run(move |app| {
            app.settings.number_format = NUMBER_FORMATS[index.clamp(0, 2) as usize].to_string();
            app.save_settings();
            app.calc
                .configure(&app.settings.currency, &app.settings.number_format);
        })
    });
    ui.on_refresh_apps(|| {
        run(|app| {
            app.start_scan();
            app.ui.set_apps_info(app.apps_info().into());
            app.ui.set_scanning_apps(app.scanning);
        })
    });
    ui.on_refresh_rates(|| {
        run(|app| {
            app.calc.refresh_in_background(true, |_| {
                run_from_any_thread(|app| {
                    app.ui.set_rates_info(app.calc.rates_info().into());
                    app.ui.set_updating_rates(false);
                })
            });
            app.ui.set_rates_info(app.calc.rates_info().into());
            app.ui.set_updating_rates(app.calc.is_fetching());
        })
    });
    ui.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    ui.window().on_winit_window_event(|_, event| {
        if let winit::event::WindowEvent::Focused(false) = event {
            slint::Timer::single_shot(Duration::ZERO, || run(|app| app.on_focus_lost()));
        }
        EventResult::Propagate
    });
}

fn main() {
    let profile = std::env::var("ASYAR_LIGHT_PROFILE").unwrap_or_default();
    let win::Instance::Primary(instance) = win::claim_instance(&profile) else {
        return;
    };
    let data_dir = settings::data_dir(&profile);
    logger::init(&data_dir);
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
    let started_hidden = std::env::args().any(|a| a == "--autostart");

    let selected = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes.with_skip_taskbar(true).with_resizable(false)
        })
        .select();
    if let Err(e) = selected {
        log::error!("could not start the UI backend: {e}");
        return;
    }
    let ui = match AppWindow::new() {
        Ok(ui) => ui,
        Err(e) => {
            log::error!("could not create the window: {e}");
            return;
        }
    };
    // Windows 11's own typefaces where they exist; the UI defaults to the
    // ones Windows 10 has.
    let theme = ui.global::<Theme>();
    if win::has_system_font("SegoeIcons.ttf") {
        theme.set_icon_font("Segoe Fluent Icons".into());
    }
    if win::has_system_font("SegUIVar.ttf") {
        theme.set_text_font("Segoe UI Variable Text".into());
        theme.set_display_font("Segoe UI Variable Display".into());
    }
    wire_callbacks(&ui);

    let settings = Settings::load(&data_dir.join("settings.json"));
    let usage: HashMap<String, Usage> = std::fs::read_to_string(data_dir.join("usage.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let calc = Calculator::new(&data_dir);
    calc.configure(&settings.currency, &settings.number_format);
    calc.refresh_in_background(false, |_| {});

    let hotkeys = GlobalHotKeyManager::new()
        .map_err(|e| log::error!("hotkeys: {e}"))
        .ok();
    let hotkey = hotkeys.as_ref().and_then(|manager| {
        let key = hotkey::parse(&settings.hotkey)?;
        match manager.register(key) {
            Ok(()) => Some(key),
            Err(e) => {
                log::warn!("could not register {}: {e}", settings.hotkey);
                None
            }
        }
    });
    GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
        if event.state() == HotKeyState::Pressed {
            run_from_any_thread(|app| {
                if !app.recording {
                    app.toggle();
                }
            });
        }
    }));

    instance.listen(|| run_from_any_thread(|app| app.show()));

    let app = App {
        ui,
        profile,
        data_dir,
        settings,
        usage,
        apps: Vec::new(),
        scanned_at: None,
        scanning: false,
        items: Vec::new(),
        offset: 0,
        selected: 0,
        moved: false,
        icons: IconCache {
            by_id: HashMap::new(),
            requests: spawn_icon_worker(),
        },
        calc,
        hotkeys,
        hotkey,
        visible: false,
        shown_at: None,
        show_requested_at: None,
        home: None,
        recording: false,
        held: Vec::new(),
        dark: false,
        status: None,
        _tray: build_tray(),
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    run(|app| app.start_scan());
    if !started_hidden {
        slint::Timer::single_shot(Duration::ZERO, || run(|app| app.show()));
    }

    if let Err(e) = slint::run_event_loop_until_quit() {
        log::error!("event loop: {e}");
    }
    APP.with(|cell| cell.borrow_mut().take());
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    const M: ListMetrics = ListMetrics {
        max_rows: usize::MAX,
        room: 412.0,
        row: 48.0,
        tall_row: 68.0,
        header: 28.0,
    };

    fn app(name: &str) -> Item {
        Item::App {
            id: name.to_lowercase(),
            name: name.into(),
        }
    }

    fn apps(count: usize) -> Vec<Item> {
        (0..count).map(|i| app(&format!("App {i}"))).collect()
    }

    fn answer(value: &str) -> Item {
        Item::Calc(asyar_calculator::CalcResult::new(value, "", CalcKind::Math))
    }

    #[test]
    fn rows_share_one_icon_request_per_app_even_after_scrolling() {
        let (requests, rx) = mpsc::channel();
        let mut cache = IconCache {
            by_id: HashMap::new(),
            requests,
        };
        let first = cache.request("paint", 48);
        let other = cache.request("notepad", 48);
        let scrolled = cache.request("paint", 48);
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [("paint".into(), 48), ("notepad".into(), 48)]
        );
        assert_eq!(first.row_count(), 0);
        // A non-square, translucent bitmap catches stride and alpha mistakes
        // when the UI converts the worker's raw pixels into a Slint image.
        let rgba = [32, 16, 8, 64, 0, 0, 0, 0];
        let pixels = || apps::IconPixels {
            width: 2,
            height: 1,
            rgba: rgba.to_vec(),
        };
        cache.complete("paint", pixels());
        assert_eq!(first, scrolled);
        let image = scrolled.row_data(0).unwrap();
        let buffer = image.to_rgba8_premultiplied().unwrap();
        assert_eq!((buffer.width(), buffer.height()), (2, 1));
        assert_eq!(buffer.as_bytes(), rgba);
        assert_eq!(other.row_count(), 0);
        assert_eq!(cache.request("paint", 48), scrolled);
        assert!(rx.try_recv().is_err());

        // A rescan removed this app before its icon arrived.
        cache.by_id.remove("notepad");
        cache.complete("notepad", pixels());
        assert!(!cache.by_id.contains_key("notepad"));
    }

    #[test]
    fn each_section_is_labelled_once() {
        let home = [app("Notepad"), app("Paint")];
        assert_eq!(section_labels(&home, 0, 2, true), vec!["Recent", ""]);
        assert_eq!(
            section_labels(&home, 0, 2, false),
            vec!["Results \u{00B7} 2", ""]
        );
        let mixed = [answer("4"), app("Notepad"), Item::Command(Command::Quit)];
        assert_eq!(
            section_labels(&mixed, 0, 3, false),
            vec!["Calculator", "Results \u{00B7} 2", ""]
        );
        // Scrolled: the first row shown carries its section's label again.
        assert_eq!(
            section_labels(&mixed, 2, 1, false),
            vec!["Results \u{00B7} 2"]
        );
        let warned = [Item::Notice(Notice::HotkeyTaken), app("Notepad")];
        assert_eq!(
            section_labels(&warned, 0, 2, true),
            vec!["Needs attention", "Recent"]
        );
        assert!(section_labels(&[], 0, 0, true).is_empty());
    }

    #[test]
    fn compact_search_shows_five_results_and_scrolls_to_the_rest() {
        let compact = ListMetrics { max_rows: 5, ..M };
        let items = apps(20);
        assert_eq!(scroll_thumb(&apps(6), 0, false, compact), (5.0 / 6.0, 0.0));
        assert_eq!(scroll_thumb(&apps(6), 1, false, compact).1, 1.0);
        assert_eq!(
            page_at(&items, 0, false, compact),
            Page { whole: 5, drawn: 5 }
        );
        assert_eq!(last_page_offset(&items, false, compact), 15);
        assert_eq!(scroll_offset(0, 5, &items, false, compact), 1);
        assert_eq!(page_at(&items, 15, false, compact).whole, 5);
        assert_eq!(page_at(&apps(2), 0, false, compact).whole, 2);
        let mut mixed = vec![answer("4")];
        mixed.extend(apps(10));
        assert_eq!(page_at(&mixed, 0, false, compact).drawn, 5);
    }

    #[test]
    fn eight_results_fill_the_list() {
        assert_eq!(rows_that_fit(&apps(20), 0, false, M), 8);
        assert_eq!(rows_that_fit(&apps(3), 0, false, M), 3);
        assert_eq!(rows_that_fit(&apps(20), 15, false, M), 5);
        assert_eq!(rows_that_fit(&[], 0, false, M), 0);
    }

    #[test]
    fn the_usual_mixes_end_on_a_whole_row() {
        // A label and eight rows: 28 + 8 x 48 = 412, nothing over.
        let plain = page_at(&apps(20), 0, false, M);
        assert_eq!((plain.whole, plain.drawn), (8, 8));
        // An answer under its label, then six rows under theirs: 412 again.
        let mut items = vec![answer("4")];
        items.extend(apps(20));
        let mixed = page_at(&items, 0, false, M);
        assert_eq!((mixed.whole, mixed.drawn), (7, 7));
        // Scrolled past the answer it is a plain list again.
        assert_eq!(rows_that_fit(&items, 1, false, M), 8);
        // A notice takes the same room as an answer.
        let mut home = vec![Item::Notice(Notice::HotkeyTaken)];
        home.extend(apps(8));
        let warned = page_at(&home, 0, true, M);
        assert_eq!((warned.whole, warned.drawn), (7, 7));
    }

    #[test]
    fn space_left_over_shows_the_top_of_the_next_row() {
        // Two answers leave 28px under the fourth row: the fifth is drawn, cut off.
        let mut items = vec![answer("4"), answer("5")];
        items.extend(apps(20));
        let page = page_at(&items, 0, false, M);
        assert_eq!((page.whole, page.drawn), (6, 7));
        // Nothing more to show: nothing extra is drawn.
        let short = page_at(&apps(3), 0, false, M);
        assert_eq!((short.whole, short.drawn), (3, 3));
    }

    #[test]
    fn a_row_too_tall_for_the_list_is_still_shown() {
        let cramped = ListMetrics { room: 40.0, ..M };
        assert_eq!(rows_that_fit(&apps(5), 0, false, cramped), 1);
    }

    #[test]
    fn the_thumb_follows_the_list_by_height() {
        // Everything fits: no thumb.
        assert_eq!(scroll_thumb(&apps(8), 0, false, M), (1.0, 0.0));
        assert_eq!(scroll_thumb(&[], 0, true, M), (1.0, 0.0));
        // A label and twenty rows are 988px tall; 412 of them are on screen.
        let (share, top) = scroll_thumb(&apps(20), 0, false, M);
        assert!((share - 412.0 / 988.0).abs() < 1e-4);
        assert_eq!(top, 0.0);
        assert_eq!(scroll_thumb(&apps(20), 6, false, M).1, 0.5);
        assert_eq!(scroll_thumb(&apps(20), 12, false, M).1, 1.0);
    }

    #[test]
    fn an_empty_list_explains_itself() {
        let title = |query, scanning| empty_note(query, scanning).map(|note| note.title);
        assert_eq!(
            title("", true).as_deref(),
            Some("Finding your apps\u{2026}")
        );
        assert_eq!(
            title("zz", true).as_deref(),
            Some("Finding your apps\u{2026}")
        );
        assert_eq!(
            title("zz", false).as_deref(),
            Some("No results for \u{201C}zz\u{201D}")
        );
        // Nothing typed and nothing found yet is not a failure: no message.
        assert_eq!(title("", false), None);
    }

    #[test]
    fn an_answer_does_not_repeat_the_question() {
        // An echo of the query goes above the answer; nothing is left to add.
        let math = answer_lines("128 * 4.5", CalcKind::Math, "128 * 4.5");
        assert_eq!(math.expression, "128 \u{00D7} 4.5");
        assert_eq!(math.meta, "");
        let unit = answer_lines("5 ft  to cm", CalcKind::Unit, "5 ft to cm");
        assert_eq!(
            (unit.expression.as_str(), unit.meta.as_str()),
            ("5 ft to cm", "")
        );
        // What follows the echo is new, and reads as a caption of its own.
        let money = answer_lines(
            "120 usd to eur",
            CalcKind::Currency,
            "120 USD to EUR \u{00B7} rates updated 5 h ago",
        );
        assert_eq!(money.expression, "120 USD to EUR");
        assert_eq!(money.meta, "Rates updated 5 h ago");
    }

    #[test]
    fn an_answer_says_how_the_question_was_read() {
        // Not an echo: the question stays as typed and the detail explains it.
        let date = answer_lines(
            " days until christmas ",
            CalcKind::Date,
            "Fri, Dec 25, 2026",
        );
        assert_eq!(date.expression, "days until christmas");
        assert_eq!(date.meta, "Fri, Dec 25, 2026");
        let implied = answer_lines(
            "50 gbp",
            CalcKind::Currency,
            "50 GBP to USD \u{00B7} rates updated 2 h ago",
        );
        assert_eq!(implied.expression, "50 gbp");
        assert_eq!(implied.meta, "50 GBP to USD \u{00B7} rates updated 2 h ago");
    }

    #[test]
    fn typed_arithmetic_reads_like_handwriting() {
        assert_eq!(
            written_by_hand(CalcKind::Math, "128 * 4.5"),
            "128 \u{00D7} 4.5"
        );
        assert_eq!(
            written_by_hand(CalcKind::Math, "2 ** 8 * 3"),
            "2 ** 8 \u{00D7} 3"
        );
        assert_eq!(written_by_hand(CalcKind::Unit, "5 ft * 2"), "5 ft * 2");
    }

    #[test]
    fn a_number_is_parted_from_its_unit() {
        assert_eq!(split_unit("109.32 EUR"), ("109.32", "EUR"));
        assert_eq!(split_unit("152.4 cm"), ("152.4", "cm"));
        assert_eq!(split_unit("1,234.5 km"), ("1,234.5", "km"));
        assert_eq!(split_unit("34 days"), ("34", "days"));
        assert_eq!(split_unit("3:45 PM"), ("3:45", "PM"));
        // Nothing to part, or not a plain number and a word.
        assert_eq!(split_unit("576"), ("576", ""));
        assert_eq!(split_unit("4 : 3"), ("4 : 3", ""));
        assert_eq!(split_unit("5 ft 2 in"), ("5 ft 2 in", ""));
        assert_eq!(split_unit("0xFF"), ("0xFF", ""));
        assert_eq!(split_unit("Thu, Dec 25"), ("Thu, Dec 25", ""));
        assert_eq!(split_unit(""), ("", ""));
    }

    #[test]
    fn selection_stays_in_range() {
        assert_eq!(move_selection(0, -1, 5), 0);
        assert_eq!(move_selection(4, 1, 5), 4);
        assert_eq!(move_selection(2, 8, 30), 10);
        assert_eq!(move_selection(3, 1, 0), 0);
    }

    #[test]
    fn paging_matches_a_full_scan_on_mixed_rows() {
        let items = [
            Item::Notice(Notice::HotkeyTaken),
            answer("4"),
            answer("5"),
            app("Paint"),
            Item::Command(Command::Quit),
            app("Notepad"),
            answer("6"),
            app("Clock"),
        ];
        for len in 0..=items.len() {
            let items = &items[..len];
            for max_rows in [0, 1, 3, 5, usize::MAX] {
                // A tall row and an app under separate headers need 172px,
                // with half a pixel of rounding slack.
                for room in [40.0, 171.49, 171.5, 200.0, 412.0] {
                    let m = ListMetrics {
                        max_rows,
                        room,
                        ..M
                    };
                    let end = |i| i + rows_that_fit(items, i, false, m);
                    let last = (0..len).find(|&i| end(i) >= len).unwrap_or(0);
                    assert_eq!(last_page_offset(items, false, m), last);
                    for offset in (0..=len).chain([usize::MAX]) {
                        for selected in (0..=len).chain([usize::MAX]) {
                            let expected = (offset.min(selected)..len)
                                .find(|&i| selected < end(i))
                                .unwrap_or(len)
                                .min(last);
                            assert_eq!(
                                scroll_offset(offset, selected, items, false, m),
                                expected,
                                "len={len}, offset={offset}, selected={selected}, {m:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        let items = apps(20);
        assert_eq!(scroll_offset(0, 3, &items, false, M), 0);
        assert_eq!(scroll_offset(0, 8, &items, false, M), 1);
        assert_eq!(scroll_offset(10, 4, &items, false, M), 4);
        assert_eq!(scroll_offset(15, 19, &items, false, M), 12);
        assert_eq!(scroll_offset(0, 2, &apps(3), false, M), 0);
        assert_eq!(scroll_offset(0, 0, &[], false, M), 0);
    }

    #[test]
    fn scrolling_stops_at_the_last_full_page() {
        assert_eq!(last_page_offset(&apps(20), false, M), 12);
        assert_eq!(last_page_offset(&apps(8), false, M), 0);
        let mut items = vec![answer("4")];
        items.extend(apps(20));
        // Twenty apps after the answer: the last eight start at index 13.
        assert_eq!(last_page_offset(&items, false, M), 13);
        // The answer and six apps are in view; the seventh app scrolls the list.
        assert_eq!(scroll_offset(0, 6, &items, false, M), 0);
        assert_eq!(scroll_offset(0, 7, &items, false, M), 1);
    }
}
