//! Asyar Light: a native launcher for apps, math and currency conversion.
//!
//! One process, one window drawn by Slint's software renderer, no web engine.
//! The window is created on first use and hidden, never destroyed, between uses.

#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Asyar Light currently supports Windows only.");

mod apps;
mod calc;
mod currencies;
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
use crate::search::{Command, Item, Usage};
use crate::settings::{CurrencyEntry, Settings, ThemeChoice, NUMBER_FORMATS};

slint::include_modules!();

/// How long the first show waits for the event loop to create the native
/// window before going ahead without styling it.
const NATIVE_WINDOW_WAIT: Duration = Duration::from_secs(2);
const RESCAN_AFTER: Duration = Duration::from_secs(10 * 60);
/// Focus changes this soon after showing come from Windows settling the
/// foreground window, not from the user clicking away.
const FOCUS_GRACE: Duration = Duration::from_millis(400);
/// How long a shown window may stay cloaked waiting for its first paint.
/// The paint normally lands within a frame or two.
const REVEAL_WAIT: Duration = Duration::from_millis(150);

// Code points shared by Segoe Fluent Icons and Segoe MDL2 Assets.
const GLYPH_APP: &str = "\u{E71D}";
const GLYPH_CALC: &str = "\u{E8EF}";
const GLYPH_UNIT: &str = "\u{ECC6}";
const GLYPH_MONEY: &str = "\u{E825}";
const GLYPH_DATE: &str = "\u{E787}";
const GLYPH_TIME: &str = "\u{E823}";
const GLYPH_COLOR: &str = "\u{E790}";
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_SCAN: &str = "\u{E895}";
const GLYPH_WARN: &str = "\u{E7BA}";
const GLYPH_DONE: &str = "\u{E73E}";

const HOTKEY_HELP: &str = "Shows and hides Asyar Light from anywhere";

/// The heights the list is built from, in logical pixels. They come from the
/// UI's own metrics, so the paging below always agrees with what is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListMetrics {
    /// Maximum number of results visible at once.
    pub max_rows: usize,
    /// Height available to rows.
    pub room: f32,
    /// Every row, an answer among apps included.
    pub row: f32,
}

/// What the list shows from a given scroll position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Rows that fit completely. Paging and the selection work in these.
    pub whole: usize,
    /// Rows to draw: the whole ones, plus one more that is cut off when
    /// there is space left over and more of the list below.
    pub drawn: usize,
}

/// Space left under the last whole row has to be more than this before the
/// next row is drawn into it. Less would show a sliver of padding, not a row.
const SLIVER: f32 = 8.0;

/// Lays out rows from `offset` within the pixel budget and result limit.
pub fn page_at(items: &[Item], offset: usize, m: ListMetrics) -> Page {
    let left = items.len().saturating_sub(offset);
    // Half a pixel of slack for rounding; always show at least one row.
    let fit = (((m.room + 0.5) / m.row) as usize).max(1);
    let whole = fit.min(m.max_rows).min(left);
    let over = m.room - whole as f32 * m.row;
    // Space left over shows the top of the next row, not a blank band.
    let cut = whole < left && whole < m.max_rows && over > SLIVER;
    Page {
        whole,
        drawn: whole + usize::from(cut),
    }
}

/// How many items, starting at `offset`, fit the list completely.
pub fn rows_that_fit(items: &[Item], offset: usize, m: ListMetrics) -> usize {
    page_at(items, offset, m).whole
}

/// The first offset from which the rest of the list fits. Scrolling any
/// further would only open a gap under the last row.
pub fn last_page_offset(items: &[Item], m: ListMetrics) -> usize {
    // Earlier pages cannot reach the end, even if every row fits by height.
    (items.len().saturating_sub(m.max_rows)..items.len())
        .find(|&offset| offset + rows_that_fit(items, offset, m) >= items.len())
        .unwrap_or(0)
}

/// Keeps `selected` among the rows that fit from `offset`.
pub fn scroll_offset(offset: usize, selected: usize, items: &[Item], m: ListMetrics) -> usize {
    let last = last_page_offset(items, m);
    // The selected row itself takes one of the available slots.
    let first = selected.saturating_sub(m.max_rows.saturating_sub(1));
    let mut offset = offset.clamp(first, selected);
    while offset < last && selected >= offset + rows_that_fit(items, offset, m) {
        offset += 1;
    }
    offset.min(last)
}

/// The scroll thumb: how much of the list is on screen, by height, and how
/// far down it is. Both run from 0 to 1; a list that fits is `(1.0, 0.0)`.
pub fn scroll_thumb(items: &[Item], offset: usize, m: ListMetrics) -> (f32, f32) {
    let total = items.len() as f32 * m.row;
    let last = last_page_offset(items, m);
    if last == 0 {
        return (1.0, 0.0);
    }
    (
        (m.room / total).min(m.max_rows as f32 / items.len() as f32),
        offset.min(last) as f32 / last as f32,
    )
}

/// Whether two items are the same choice: apps and commands by what they
/// launch (an app may be renamed between scans), answers by value.
fn same_item(a: &Item, b: &Item) -> bool {
    match (a, b) {
        // A list holds one answer; its value and rates' age may have changed.
        (Item::Calc(_), Item::Calc(_)) => true,
        _ => match (a.usage_key(), b.usage_key()) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
    }
}

/// What the list says when a search finds nothing, or apps are still being
/// found.
#[derive(Debug, PartialEq)]
pub struct Note {
    pub glyph: &'static str,
    pub title: String,
    pub detail: String,
    /// What Enter does about it, when something can be done ("Change
    /// default"); empty when nothing can.
    pub action: &'static str,
    /// The same action as it is said ("Press Enter to change your default
    /// currency"), by the announcement and the note's description alike.
    pub action_said: &'static str,
}

impl Note {
    /// Shared by the live announcement and the note's accessible label.
    fn spoken_description(&self) -> String {
        let mut said = format!("{}. {}", self.title, self.detail);
        if !self.action_said.is_empty() {
            said.push_str(". ");
            said.push_str(self.action_said);
        }
        said
    }
}

/// How exchange rates stand, for a search that found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rates<'a> {
    Loaded,
    /// Downloaded, but without the `default` currency, so an amount that
    /// leaves out its target cannot be converted; `example` is a target the
    /// rates do carry, to suggest instead, when there is one.
    LoadedWithout {
        default: &'a str,
        example: Option<&'a str>,
    },
    Downloading,
    Missing,
}

/// A target to suggest for `query` when the default currency has no rate:
/// a common currency the rates carry that is neither the default nor one
/// the query names, as the calculator reads it (so `€50` names EUR). None
/// when no such currency is carried.
pub fn example_target(
    query: &str,
    default: &str,
    has_rate: impl Fn(&str) -> bool,
) -> Option<&'static str> {
    let read = asyar_calculator::normalize::normalize(query).to_ascii_uppercase();
    let named: Vec<&str> = read.split(|c: char| !c.is_ascii_alphabetic()).collect();
    ["EUR", "USD", "GBP", "JPY", "CHF"]
        .into_iter()
        .find(|code| *code != default && !named.contains(code) && has_rate(code))
}

/// The message for a search that found nothing.
pub fn empty_note(query: &str, still_scanning: bool, rates: Rates) -> Note {
    let money = asyar_calculator::normalize::mentions_currency(query);
    match rates {
        Rates::Downloading | Rates::Missing if money => Note {
            glyph: "",
            action: "",
            action_said: "",
            title: "Exchange rates aren\u{2019}t loaded yet".into(),
            detail: if rates == Rates::Downloading {
                "Downloading them now \u{00B7} the answer appears when they arrive".into()
            } else {
                "Update them in settings (Ctrl+,) to convert currencies".into()
            },
        },
        // Only an amount with no target needs the default; a query that
        // names its own target fails for its own reasons.
        Rates::LoadedWithout { default, example }
            if asyar_calculator::normalize::omits_currency_target(query) =>
        {
            // A setting stands in the way, as with a hotkey another app
            // holds: a warning, and the fix on Enter.
            // The second line is a whole query to type, as the calculator
            // reads what was typed.
            let detail = match example {
                Some(target) => format!(
                    "Try \u{201C}{} to {target}\u{201D}",
                    asyar_calculator::normalize::normalize(query)
                ),
                None => "Or add a target currency".to_string(),
            };
            Note {
                glyph: GLYPH_WARN,
                title: format!("No exchange rate for {default}, your default currency"),
                detail,
                action: "Change default",
                action_said: "Press Enter to change your default currency",
            }
        }
        _ if still_scanning => Note {
            glyph: GLYPH_SCAN,
            action: "",
            action_said: "",
            title: "Finding your apps\u{2026}".into(),
            detail: "This only takes a moment".into(),
        },
        _ => Note {
            // The search field above already shows a magnifier.
            glyph: "",
            action: "",
            action_said: "",
            title: format!("No results for \u{201C}{query}\u{201D}"),
            detail: "Check the spelling, or press Esc to clear".into(),
        },
    }
}

fn answer_glyph(kind: CalcKind) -> &'static str {
    match kind {
        CalcKind::Unit => GLYPH_UNIT,
        CalcKind::Currency => GLYPH_MONEY,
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
    /// Anything the answer adds beyond the question: `rates fetched 5 h ago`.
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
    let (head, tail) = detail.split_once(" \u{00B7} ").unwrap_or((detail, ""));
    let (expression, meta) = if same_text(head, query) {
        (head, tail)
    } else {
        (query.trim(), detail)
    };
    AnswerLines {
        expression: written_by_hand(kind, expression),
        meta: meta.to_string(),
    }
}

/// The same words, ignoring case and spacing.
fn same_text(a: &str, b: &str) -> bool {
    let tidy = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    tidy(a) == tidy(b)
}

/// The line over a lone answer, read as on a calculator: what goes in,
/// then `=`, with the answer below. Arithmetic keeps its whole expression
/// (`128 × 4.5 =`); a conversion keeps its amount, since the answer names
/// the target (`5 ft =` over `152.4 cm`).
pub fn question_line(kind: CalcKind, lines: &AnswerLines) -> String {
    let converts = matches!(kind, CalcKind::Unit | CalcKind::Currency);
    match lines.expression.split_once(" to ") {
        Some((amount, _)) if kind == CalcKind::Currency => format!("{amount} \u{2248}"),
        Some((amount, _)) if converts => format!("{amount} ="),
        _ if kind == CalcKind::Math => format!("{} =", lines.expression),
        _ => lines.expression.clone(),
    }
}

/// What a lone answer adds beyond the question, set apart from it:
/// `Rates fetched 5 min ago`.
pub fn answer_note(lines: &AnswerLines) -> String {
    let mut chars = lines.meta.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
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

/// Splits an answer into its number and its unit so the two can be set in
/// different voices: `109.32 EUR` is `109.32` and `EUR`. Anything that is
/// not a plain number followed by a word (a date, `5 ft 2 in`, `0xFF`) is
/// left whole.
/// A command matched by a query too short to mean it, such as `co` for
/// Settings (by "config"). Shown once apps are known, where it ranks
/// among them; held back while they are not, so it is not the default.
pub fn is_weak_command(item: &Item, query: &str) -> bool {
    matches!(item, Item::Command(_)) && query.trim().chars().count() < 4
}

/// How many currencies the picker holds; it shows five at a time.
const PICKER_ROWS: usize = 200;

/// The narrowest the window gets on a small screen; labels elide past it.
const MIN_WIDTH: f32 = 480.0;

/// The window's width on a work area `available` logical pixels wide:
/// `full`, or narrower with 16px clear on each side, but not under
/// `MIN_WIDTH` unless the screen itself is.
pub fn fit_width(full: f32, available: f32) -> f32 {
    full.min(available - 32.0).max(MIN_WIDTH.min(available))
}

/// Whether a `0xRRGGBB` colour is dark enough to want light text.
pub fn is_dark_rgb(rgb: u32) -> bool {
    let (r, g, b) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    r * 299 + g * 587 + b * 114 < 128_000
}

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
    /// The last scan of the Start menu failed; the apps found before stay.
    scan_failed: bool,
    /// The last exchange-rate download failed; saved rates stay in use.
    rates_failed: bool,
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
    /// A message for the footer, such as "Could not open Paint".
    status: Option<(Tone, String)>,
    /// The answer just copied, as an index into `items`.
    copied: Option<usize>,
    /// Speaks an empty search's message once typing pauses.
    note_timer: slint::Timer,
    /// The currency field holds an edit not yet taken or put back.
    currency_editing: bool,
    /// The currency error last scheduled to be said, so a changed one is said
    /// again and the same one is not repeated.
    currency_error_said: String,
    /// Counts the lists the picker has shown, so a delayed announcement
    /// can tell the list it was made in from a later one.
    currency_list: std::cell::Cell<u64>,
    /// The list was closed with the chevron during this edit; a rates
    /// refresh keeps it closed.
    currency_list_closed: bool,
    /// The empty search's message on screen, as it would be said.
    shown_note: String,
    /// Sets an announcement after the region has been cleared.
    announce_timer: slint::Timer,
    /// A currency code entered before any rates were loaded, checked when
    /// they arrive.
    pending_currency: Option<String>,
    /// The search note shown has a fix that Enter applies.
    note_fix: bool,
    /// Counts copies, so a close scheduled by one copy is not done by another.
    copy_count: u64,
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

    /// Writes the settings, and says in settings' footer if that failed.
    fn save_settings(&self) -> bool {
        let saved = match self.settings.save(&self.settings_path()) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("could not save settings: {e}");
                false
            }
        };
        self.ui.set_save_failed(!saved);
        saved
    }

    fn apply_theme(&mut self) {
        // A Contrast theme in Windows overrides the choice in settings.
        let contrast = win::contrast_colors();
        let theme = self.ui.global::<Theme>();
        theme.set_contrast(contrast.is_some());
        if let Some(c) = contrast {
            let color =
                |v: u32| slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
            theme.set_sys_window(color(c.window));
            theme.set_sys_text(color(c.text));
            theme.set_sys_gray(color(c.gray));
            theme.set_sys_highlight(color(c.highlight));
            theme.set_sys_highlight_text(color(c.highlight_text));
            theme.set_sys_button(color(c.button));
            theme.set_sys_button_text(color(c.button_text));
        }
        self.dark = match (contrast, self.settings.theme) {
            (Some(c), _) => is_dark_rgb(c.window),
            (None, ThemeChoice::System) => win::system_prefers_dark(),
            (None, ThemeChoice::Light) => false,
            (None, ThemeChoice::Dark) => true,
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

    /// The window's width: its designed width, narrowed to fit the work
    /// area it opens on.
    fn width(&self) -> f32 {
        let full = self.ui.global::<Metrics>().get_width();
        match self.home {
            Some((area, _)) => fit_width(full, area.width as f32 / area.scale),
            None => full,
        }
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

    fn list_metrics(&self) -> ListMetrics {
        let metrics = self.ui.global::<Metrics>();
        let mut room = metrics.get_body() - 2.0 * metrics.get_inset();
        if let Some((area, _)) = self.home {
            // The window is held to the screen; the list is what gives way.
            let screen = area.height as f32 / area.scale;
            // While a list shows, something was typed: the hotkey warning,
            // which belongs to the empty bar, is gone, and only a report is left.
            let footer = if self.status.is_some() {
                metrics.get_footer() + 1.0
            } else {
                0.0
            };
            let around = metrics.get_bar() + 1.0 + footer + 2.0 * metrics.get_inset();
            room = room.min(screen - around);
        }
        ListMetrics {
            max_rows: 5,
            room,
            row: metrics.get_row(),
        }
    }

    /// How many rows are on screen from the current scroll position.
    fn page(&self) -> usize {
        rows_that_fit(&self.items, self.offset, self.list_metrics())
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
        let full = self.ui.global::<Metrics>().get_width();
        self.home = win::work_area_under_cursor().map(|area| {
            let width = fit_width(full, area.width as f32 / area.scale);
            (area, win::launcher_origin(area, width))
        });
        if let Some((_, (x, y))) = self.home {
            self.ui
                .window()
                .set_position(slint::PhysicalPosition::new(x, y));
        }
        self.update_results("");
        // Keep the border from appearing ahead of what it surrounds: the
        // window stays cloaked until its first paint after showing.
        self.with_hwnd(win::cloak_until_painted);
        if let Err(e) = self.ui.show() {
            self.with_hwnd(win::reveal);
            log::error!("could not show the window: {e}");
            return;
        }
        // Should that paint never come, show the window anyway.
        slint::Timer::single_shot(REVEAL_WAIT, || run(|app| app.with_hwnd(win::reveal)));
        self.visible = true;
        self.shown_at = Some(Instant::now());
        self.focus();
        if self.scanned_at.is_none_or(|t| t.elapsed() > RESCAN_AFTER) {
            self.start_scan();
        }
    }

    /// Runs `f` on the native window, once there is one.
    fn with_hwnd(&self, f: impl FnOnce(windows::Win32::Foundation::HWND)) {
        self.ui.window().with_winit_window(|w| {
            if let Some(hwnd) = win::hwnd_of(w) {
                f(hwnd);
            }
        });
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
        self.note_timer.stop();
        self.announce_timer.stop();
        self.ui.set_announcement(SharedString::new());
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
            let mut items = search::search(query, &self.apps, &self.usage, calc, now_secs());
            if self.apps.is_empty() && self.scanning {
                items.retain(|item| !is_weak_command(item, query));
            }
            items
        };
        self.offset = 0;
        self.selected = 0;
        self.moved = false;
        self.status = None;
        self.copied = None;
        self.render();
    }

    fn icon_size(&self) -> u32 {
        let logical = self.ui.global::<Metrics>().get_icon();
        (logical * self.ui.window().scale_factor())
            .round()
            .max(logical) as u32
    }

    fn render(&mut self) {
        self.note_timer.stop();
        self.shown_note.clear();
        self.note_fix = false;
        let query = self.ui.get_query().trim().to_string();
        let at_home = query.is_empty();
        let metrics = self.list_metrics();
        let page = page_at(&self.items, self.offset, metrics);
        let size = self.icon_size();
        let visible = &self.items[self.offset..self.offset + page.drawn];
        let mut rows = Vec::with_capacity(page.drawn.max(1));
        for (i, item) in visible.iter().enumerate() {
            let mut row = Row {
                done: self.copied == Some(self.offset + i),
                position: if self.items.len() > 1 {
                    format!("{} of {}", self.offset + i + 1, self.items.len()).into()
                } else {
                    SharedString::new()
                },
                ..Row::default()
            };
            match item {
                Item::App { id, name } => {
                    row.title = name.into();
                    row.action = "Open".into();
                    row.icon = self.icons.request(id, size);
                    row.glyph = GLYPH_APP.into();
                }
                Item::Calc(r) => {
                    let (approx, value) = match r.value.strip_prefix('\u{2248}') {
                        Some(rest) => (true, rest.trim_start()),
                        None => (false, r.value.as_str()),
                    };
                    let (number, unit) = split_unit(value);
                    let lines = answer_lines(&query, r.kind, &r.detail);
                    // An approximate value's sign goes with the question, as
                    // on a calculator: `pi ≈` over `3.14…`, never `pi =` over
                    // `≈ 3.14…`.
                    let asked = question_line(r.kind, &lines);
                    let asked = if approx {
                        format!(
                            "{} \u{2248}",
                            asked.trim_end_matches(" =").trim_end_matches(" \u{2248}")
                        )
                    } else {
                        asked
                    };
                    row.title = number.into();
                    row.unit = unit.into();
                    row.glyph = if row.done {
                        GLYPH_DONE
                    } else {
                        answer_glyph(r.kind)
                    }
                    .into();
                    row.action = "Copy".into();
                    if self.items.len() == 1 {
                        // With the list to itself an answer is a card: the
                        // question over it, and what Enter does beside it.
                        row.kind = RowKind::Hero;
                        row.expression = asked.into();
                        row.tag = answer_note(&lines).into();
                    } else {
                        // Among apps it is a row like theirs, tagged with
                        // the question it answers when that is not simply
                        // what was typed.
                        row.kind = RowKind::Answer;
                        // What it answers goes in front, read as on a
                        // calculator: `pi ≈ 3.14…`, `5 ft = 152.4 cm`.
                        row.expression = asked.into();
                    }
                }
                Item::Command(c) => {
                    row.title = c.title().into();
                    row.action = "Open".into();
                    row.glyph = match c {
                        Command::Settings => GLYPH_SETTINGS.into(),
                    };
                }
            }
            rows.push(row);
        }
        if rows.is_empty() && !at_home {
            let default = self.settings.currency.clone();
            let rates = if self.calc.has_rates() && !self.calc.has_rate(&default) {
                Rates::LoadedWithout {
                    default: &default,
                    example: example_target(&query, &default, |code| self.calc.has_rate(code)),
                }
            } else if self.calc.has_rates() {
                Rates::Loaded
            } else if self.calc.is_fetching() {
                Rates::Downloading
            } else {
                Rates::Missing
            };
            let note = empty_note(&query, self.scanning && self.apps.is_empty(), rates);
            self.note_fix = !note.action.is_empty();
            // Said once typing pauses: each render restarts the one timer,
            // so only the message still standing after 0.7 s is spoken.
            let said = note.spoken_description();
            self.shown_note = said.clone();
            let asked = query.clone();
            self.note_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(700),
                move || {
                    let (said, asked) = (said.clone(), asked.clone());
                    run(move |app| {
                        if app.showing_miss(&asked, &said) {
                            // Checked again as it is said: a result may
                            // have come, the view changed, or the message
                            // itself changed, meanwhile.
                            let shown = said.clone();
                            app.announce_when(said, move |app| app.showing_miss(&asked, &shown));
                        }
                    })
                },
            );
            let description = note.spoken_description();
            rows.push(Row {
                kind: RowKind::Note,
                title: note.title.into(),
                subtitle: note.detail.into(),
                glyph: note.glyph.into(),
                action: note.action.into(),
                description: description.into(),
                ..Row::default()
            });
        }
        // A hotkey that another app holds is reported wherever there is
        // nothing more pressing to say.
        let hotkey_taken = (self.hotkey.is_none() && at_home).then(|| {
            let (caption, _) = self.hotkey_caption();
            (Tone::Warn, caption)
        });
        let still_finding =
            (self.scanning && self.apps.is_empty() && !at_home && !self.items.is_empty())
                .then(|| (Tone::Neutral, "Finding your apps\u{2026}".to_string()));
        let (tone, status) = self
            .status
            .clone()
            .or(still_finding)
            .or(hotkey_taken)
            .unwrap_or((Tone::Neutral, String::new()));
        let selected = if self.items.is_empty() {
            -1
        } else {
            (self.selected - self.offset) as i32
        };
        let (share, position) = scroll_thumb(&self.items, self.offset, metrics);
        let ui_metrics = self.ui.global::<Metrics>();
        let body_height = if at_home {
            0.0
        } else {
            2.0 * ui_metrics.get_inset()
                + 2.0
                + rows
                    .iter()
                    .map(|row| match row.kind {
                        RowKind::Hero => ui_metrics.get_hero_row(),
                        RowKind::Note => ui_metrics.get_note(),
                        _ => metrics.row,
                    })
                    .sum::<f32>()
        };
        self.ui.set_search_body_height(body_height);
        self.ui.set_at_home(at_home);
        self.ui.set_rows(ModelRc::new(VecModel::from(rows)));
        self.ui.set_selected(selected);
        self.ui.set_scroll_share(share);
        self.ui.set_scroll_position(position);
        self.ui.set_status(status.into());
        self.ui.set_status_tone(tone);
        self.fit();
    }

    fn nav(&mut self, key: &str) {
        let len = self.items.len();
        match key {
            "escape" => {
                if self.ui.get_settings_open() {
                    self.close_settings();
                } else if !self.ui.get_query().trim().is_empty() {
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
            "change-hotkey" => {
                self.open_settings();
                self.start_recording();
                return;
            }
            "enter" | "note-action" if self.note_fix => {
                self.change_default_currency();
                return;
            }
            "enter" => {
                let at_home = self.ui.get_query().trim().is_empty();
                if at_home && self.hotkey.is_none() && self.hotkeys.is_some() {
                    self.open_settings();
                    self.start_recording();
                } else {
                    self.activate(self.selected);
                }
                return;
            }
            "up" => self.selected = move_selection(self.selected, -1, len),
            "down" => self.selected = move_selection(self.selected, 1, len),
            "pageup" => self.selected = move_selection(self.selected, -(self.page() as isize), len),
            "pagedown" => self.selected = move_selection(self.selected, self.page() as isize, len),
            _ => return,
        }
        self.moved = true;
        self.copied = None;
        self.offset = scroll_offset(self.offset, self.selected, &self.items, self.list_metrics());
        self.render();
    }

    /// Jumps the list to a point dragged to on the scroll marker, 0 to 1.
    fn scroll_to(&mut self, fraction: f32) {
        let last = last_page_offset(&self.items, self.list_metrics());
        self.offset = (fraction.clamp(0.0, 1.0) * last as f32).round() as usize;
        let bottom = self.offset + self.page().max(1) - 1;
        self.selected = self.selected.clamp(self.offset, bottom);
        self.moved = true;
        self.copied = None;
        self.render();
    }

    fn scrolled(&mut self, delta_y: f32) {
        self.copied = None;
        let step: isize = if delta_y > 0.0 {
            -1
        } else if delta_y < 0.0 {
            1
        } else {
            0
        };
        let last = last_page_offset(&self.items, self.list_metrics()) as isize;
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
        self.copied = None;
        self.copy_count += 1;
        self.status = None;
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
                    // Confirmed on the answer itself, so nothing moves.
                    self.copied = Some(index);
                    self.announce(format!("Copied {}", result.value));
                    let count = self.copy_count;
                    self.render();
                    slint::Timer::single_shot(Duration::from_millis(500), move || {
                        run(move |app| {
                            // Only this copy closes the window, and only if the
                            // user has not moved on: typing, moving the
                            // selection, scrolling and opening settings all
                            // clear `copied`.
                            if app.copy_count == count
                                && app.copied.is_some()
                                && !app.ui.get_settings_open()
                            {
                                app.hide();
                            }
                        })
                    });
                }
                Err(e) => {
                    log::warn!("clipboard: {e}");
                    self.status = Some((Tone::Warn, "Could not copy to the clipboard".into()));
                    self.render();
                }
            },
            Item::Command(Command::Settings) => self.open_settings(),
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
        self.scan_failed = result.is_err();
        self.scanned_at = Some(Instant::now());
        if let Ok(list) = result {
            let known: HashSet<&str> = list.iter().map(|a| a.id.as_str()).collect();
            self.icons.by_id.retain(|id, _| known.contains(id.as_str()));
            self.apps = list;
        }
        self.rerun_search();
        if self.ui.get_settings_open() {
            self.show_apps_info();
            self.ui.set_scanning_apps(false);
        }
    }

    /// Runs the current search again after what it draws on has changed
    /// (apps rescanned, rates downloaded), keeping the user's choice.
    fn rerun_search(&mut self) {
        if !self.visible || self.ui.get_settings_open() {
            return;
        }
        let query = self.ui.get_query().to_string();
        if query.trim().is_empty() {
            return;
        }
        // A fresh list starts from its own first choice. Only a selection
        // the user has moved is put back where they left it.
        let kept = self
            .moved
            .then(|| self.items.get(self.selected).cloned())
            .flatten();
        self.update_results(&query);
        // Found by identity, not position: a new ranking may have moved it.
        // Gone from the list, the list starts from its first choice.
        let found = kept.and_then(|kept| self.items.iter().position(|i| same_item(i, &kept)));
        if let Some(selected) = found {
            self.moved = true;
            self.selected = selected;
            self.offset = scroll_offset(self.offset, selected, &self.items, self.list_metrics());
            self.render();
        }
    }

    fn show_apps_info(&self) {
        let failed = self.scan_failed && !self.scanning;
        let note = if failed {
            format!(" \u{00B7} still using {} apps", self.apps.len())
        } else {
            String::new()
        };
        self.ui.set_apps_info(self.apps_info().into());
        self.ui.set_apps_note(note.into());
        self.ui.set_apps_failed(failed);
    }

    fn show_rates_info(&self) {
        self.ui.set_rates_info(self.rates_caption().into());
        self.ui
            .set_rates_failed(self.rates_failed && !self.calc.is_fetching());
    }

    /// New exchange rates: settings, a waiting currency entry and a shown
    /// answer all catch up.
    fn on_rates(&mut self, ok: bool) {
        self.rates_failed = !ok;
        self.show_rates_info();
        self.ui.set_updating_rates(false);
        if self.ui.get_settings_open() {
            self.recheck_currency();
        } else if let Some(code) = self.pending_currency.clone() {
            self.currency_edited(&code);
        }
        self.rerun_search();
    }

    fn on_icon(&mut self, id: String, pixels: Option<apps::IconPixels>) {
        if let Some(pixels) = pixels {
            self.icons.complete(&id, pixels);
        }
    }

    fn apps_info(&self) -> String {
        if self.scanning {
            "Scanning the Start menu\u{2026}".to_string()
        } else if self.scan_failed {
            "Scan failed".to_string()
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
        self.ui.set_hotkey_active(self.hotkey.is_some());
        self.ui.set_hotkeys_available(self.hotkeys.is_some());
    }

    /// What to say under the hotkey when there is no news: what it does, or
    /// that another app holds it.
    fn hotkey_caption(&self) -> (String, Tone) {
        if self.hotkeys.is_none() {
            (
                "Global hotkeys are unavailable \u{00B7} use the tray icon".to_string(),
                Tone::Warn,
            )
        } else if self.hotkey.is_some() {
            (HOTKEY_HELP.to_string(), Tone::Neutral)
        } else {
            (
                format!("{} is in use by another app", self.settings.hotkey),
                Tone::Warn,
            )
        }
    }

    /// The hotkey caption in settings, where the keys are shown beside it.
    fn settings_hotkey_caption(&self) -> (String, Tone) {
        if self.hotkeys.is_some() && self.hotkey.is_none() {
            (
                "In use by another app \u{00B7} choose another".to_string(),
                Tone::Warn,
            )
        } else {
            self.hotkey_caption()
        }
    }

    /// Says something through the window's live region. The region is
    /// cleared now and the message set in a later update, so the same
    /// message twice is still a change, and still said.
    fn announce(&self, text: String) {
        self.announce_when(text, |_| true);
    }

    /// Like `announce`, for a message that may stop being true before it
    /// is said: `still` is asked again at that moment.
    fn announce_when(&self, text: String, still: impl Fn(&App) -> bool + 'static) {
        self.ui.set_announcement(SharedString::new());
        let text = SharedString::from(text);
        let still = Rc::new(still);
        self.announce_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(150),
            move || {
                let (text, still) = (text.clone(), Rc::clone(&still));
                run(move |app| {
                    if still(app) {
                        app.ui.set_announcement(text);
                    }
                });
            },
        );
    }

    /// Whether the window is still showing that `asked` found nothing,
    /// with `said` as the message.
    fn showing_miss(&self, asked: &str, said: &str) -> bool {
        self.visible
            && !self.ui.get_settings_open()
            && self.ui.get_query().trim() == asked
            && self.items.is_empty()
            && self.shown_note == said
    }

    /// Offers the codes that start with what is in the currency field,
    /// under it. Nothing is offered for an empty field.
    fn offer_currencies(&self) {
        let typed = self.ui.get_currency().to_string();
        self.offer_currencies_for(&typed);
    }

    /// Offers the codes for `typed`; for nothing typed, the saved code
    /// first, then the common currencies.
    fn offer_currencies_for(&self, typed: &str) {
        let codes = self.calc.currency_codes();
        let mut found = if codes.is_empty() {
            currencies::options(typed, currencies::known_codes(), PICKER_ROWS)
        } else {
            currencies::options(typed, codes.iter().map(String::as_str), PICKER_ROWS)
        };
        if typed.trim().is_empty() {
            let saved = self.settings.currency.clone();
            found.retain(|(code, _)| *code != saved);
            if codes.is_empty() || codes.contains(&saved) {
                let name = currencies::name(&saved).unwrap_or(&saved).to_string();
                found.insert(0, (saved, name));
            }
            found.truncate(PICKER_ROWS);
        }
        let options: Vec<CurrencyOption> = found
            .into_iter()
            .map(|(code, name)| CurrencyOption {
                code: code.into(),
                name: name.into(),
            })
            .collect();
        self.currency_list.set(self.currency_list.get() + 1);
        self.ui.set_currency_picking(!options.is_empty());
        self.ui.set_currency_pick(0);
        self.ui.set_currency_first(0);
        let first_code = options
            .first()
            .map(|o| o.code.to_string())
            .unwrap_or_default();
        self.ui
            .set_currency_can_save(self.can_save_currency(&first_code));
        self.ui
            .set_currency_saved(self.settings.currency.as_str().into());
        self.ui.set_currency_saved_missing(
            !codes.is_empty() && !codes.contains(&self.settings.currency),
        );
        self.ui
            .set_currency_options(ModelRc::new(VecModel::from(options)));
    }

    /// Opens the list from the chevron or the keys. An edit under way,
    /// such as a code that is not a currency, is put back first, so the
    /// list and the field start from the saved code together.
    fn open_currency_picker(&mut self) {
        self.currency_list_closed = false;
        if self.currency_editing {
            let typed = self.ui.get_currency().to_string();
            self.offer_currencies_for(&typed);
            if self.ui.get_currency_picking() {
                return;
            }
            let saved = self.settings.currency.clone();
            self.ui.set_currency(saved.as_str().into());
            self.currency_edited(&saved);
        }
        self.offer_currencies_for("");
        self.show_browse_caption();
    }

    /// Opens settings with the default-currency list open, so another
    /// currency can be chosen straight away.
    fn change_default_currency(&mut self) {
        self.open_settings();
        // The field is built with the settings view; its list opens once
        // it is there.
        slint::Timer::single_shot(Duration::from_millis(60), || {
            run(|app| {
                if app.ui.get_settings_open() {
                    let next = app.ui.get_currency_open_request() + 1;
                    app.ui.set_currency_open_request(next);
                }
            })
        });
    }

    /// The field at rest: what the default currency does, or, when the
    /// downloaded rates no longer carry the saved code, that it cannot
    /// convert and what to do about it.
    fn show_resting_caption(&self) {
        let saved = &self.settings.currency;
        if self.calc.has_rates() && !self.calc.has_rate(saved) {
            self.ui.set_currency_status(
                format!("Rates for {saved} are unavailable \u{00B7} choose another currency")
                    .into(),
            );
            self.ui.set_currency_note(SharedString::new());
            self.ui.set_currency_invalid(false);
            self.ui.set_currency_warn(true);
        } else {
            self.ui.set_currency_status(self.currency_help().into());
            self.ui.set_currency_note(SharedString::new());
            self.ui.set_currency_invalid(false);
            self.ui.set_currency_warn(false);
        }
    }

    /// The caption while the list opened on the saved code is shown: why
    /// nothing can be chosen yet, or the usual help.
    fn show_browse_caption(&self) {
        let saved = &self.settings.currency;
        self.ui.set_currency_invalid(false);
        match self.rates_wait_caption() {
            Some(wait) => {
                self.ui.set_currency_status(wait.into());
                self.ui.set_currency_warn(false);
                self.ui
                    .set_currency_note(format!(" \u{00B7} still using {saved}").into());
            }
            None => {
                self.ui.set_currency_warn(false);
                self.ui.set_currency_status(self.currency_help().into());
                self.ui.set_currency_note(SharedString::new());
            }
        }
    }

    /// Why no currency can be chosen yet, when none can: downloading, or a
    /// download that failed. Every picker state takes its caption from here.
    fn rates_wait_caption(&self) -> Option<&'static str> {
        if self.calc.has_rates() {
            None
        } else if self.calc.is_fetching() {
            Some("Waiting for exchange rates")
        } else {
            Some("Update exchange rates to choose a currency")
        }
    }

    /// Whether `code` can be saved now: rates have been downloaded and it is
    /// among them. The caption, Enter and leaving the field all ask this.
    fn can_save_currency(&self, code: &str) -> bool {
        self.calc.has_rates()
            && code.len() == 3
            && code.chars().all(|c| c.is_ascii_alphabetic())
            && self.calc.has_rate(code)
    }

    /// Enter with the list closed takes the typed code when it can be saved,
    /// as leaving the field does.
    fn submit_currency(&mut self) {
        let code = self.ui.get_currency().trim().to_ascii_uppercase();
        if self.can_save_currency(&code) {
            self.ui.set_currency(code.as_str().into());
            self.currency_edited(&code);
            self.currency_list_closed = false;
        }
    }

    /// Closes the list from the chevron, keeping the edit. The caption
    /// says how the edit can be finished: a code that leaving the field
    /// would take, or the matches the list holds.
    fn dismiss_currency_picker(&mut self) {
        self.close_currency_picker();
        if !self.currency_editing {
            self.show_resting_caption();
            return;
        }
        if self.ui.get_currency_invalid() {
            return;
        }
        let saved = self.settings.currency.clone();
        let code = self.ui.get_currency().trim().to_ascii_uppercase();
        self.currency_list_closed = true;
        let (caption, note) = if let Some(wait) = self.rates_wait_caption() {
            (wait.to_string(), format!(" \u{00B7} still using {saved}"))
        } else if self.can_save_currency(&code) {
            (
                format!("Enter saves {code}"),
                format!(" \u{00B7} Esc keeps {saved}"),
            )
        } else {
            (
                "Down arrow shows matches".to_string(),
                format!(" \u{00B7} Esc keeps {saved}"),
            )
        };
        self.ui.set_currency_warn(false);
        self.ui.set_currency_status(caption.into());
        self.ui.set_currency_note(note.into());
    }

    fn close_currency_picker(&self) {
        self.ui.set_currency_picking(false);
    }

    /// The default-currency field, judged again after the rates change:
    /// a search goes on searching, a committed code is checked again.
    fn recheck_currency(&mut self) {
        let typed = self.ui.get_currency().to_string();
        if !self.currency_editing && self.ui.get_currency_picking() {
            // The list opened on the saved code: rebuilt, highlight kept.
            use slint::Model;
            let pick = self.ui.get_currency_pick();
            let offset = pick - self.ui.get_currency_first();
            let kept = self
                .ui
                .get_currency_options()
                .row_data(pick.max(0) as usize)
                .map(|option| option.code.to_string());
            self.offer_currencies_for("");
            self.show_browse_caption();
            if let Some(code) = kept {
                self.keep_currency_highlight(&code, offset);
            }
        } else if self.currency_editing {
            use slint::Model;
            let kept = self
                .ui
                .get_currency_picking()
                .then(|| {
                    self.ui
                        .get_currency_options()
                        .row_data(self.ui.get_currency_pick().max(0) as usize)
                })
                .flatten()
                .map(|option| option.code.to_string());
            let offset = self.ui.get_currency_pick() - self.ui.get_currency_first();
            self.currency_typed(&typed);
            if self.currency_list_closed {
                self.dismiss_currency_picker();
            } else if let Some(code) = kept {
                self.keep_currency_highlight(&code, offset);
            }
        } else if typed != self.settings.currency {
            self.currency_edited(&typed);
        } else if !self.ui.get_currency_picking() {
            self.show_resting_caption();
        }
    }

    /// After a list is rebuilt, puts the highlight back on `code`, `offset`
    /// rows below the first shown; a code no longer offered is replaced by
    /// the first, and that is said only within this list while it stands.
    fn keep_currency_highlight(&self, code: &str, offset: i32) {
        use slint::Model;
        let options = self.ui.get_currency_options();
        let found =
            (0..options.row_count()).find(|&i| options.row_data(i).is_some_and(|o| o.code == code));
        match found {
            Some(index) => {
                let index = index as i32;
                let last_first = (options.row_count() as i32 - self.ui.get_currency_shown()).max(0);
                self.ui.set_currency_pick(index);
                self.ui
                    .set_currency_first((index - offset).clamp(0, last_first));
            }
            None => {
                if let Some(first) = options.row_data(0) {
                    let replacement = first.code.clone();
                    let list = self.currency_list.get();
                    self.announce_when(
                        format!(
                            "{} is gone; {}, {} is highlighted",
                            code, first.code, first.name
                        ),
                        move |app| {
                            app.ui.get_currency_picking()
                                && app.currency_list.get() == list
                                && app.ui.get_currency_pick() == 0
                                && app
                                    .ui
                                    .get_currency_options()
                                    .row_data(0)
                                    .is_some_and(|o| o.code == replacement)
                        },
                    );
                }
            }
        }
    }

    /// What the default currency does, with the one in effect.
    fn currency_help(&self) -> String {
        let to = &self.settings.currency;
        let from = if to == "EUR" { "GBP" } else { "EUR" };
        format!("In search, type \u{201C}50 {from}\u{201D} to convert it to {to}")
    }

    /// The exchange rates' caption, owning up to a failed update.
    fn rates_caption(&self) -> String {
        if self.rates_failed && !self.calc.is_fetching() {
            if self.calc.has_rates() {
                "Update failed \u{00B7} using saved rates".to_string()
            } else {
                "Update failed \u{00B7} no rates yet".to_string()
            }
        } else {
            self.calc.rates_info()
        }
    }

    /// Shows the modifiers held while recording, in the order they are written.
    fn show_held(&self) {
        let keys: Vec<SharedString> = hotkey::MODIFIERS
            .iter()
            .filter(|name| self.held.contains(*name))
            .map(|name| (*name).into())
            .collect();
        let rest = if self.hotkey.is_some() {
            format!("Esc keeps {}", self.settings.hotkey)
        } else {
            "Esc cancels".to_string()
        };
        let caption = if keys.is_empty() {
            format!("Press the new shortcut \u{00B7} {rest}")
        } else {
            format!("Press the final key \u{00B7} {rest}")
        };
        self.ui.set_hotkey_status(caption.into());
        self.ui
            .set_recording_keys(ModelRc::new(VecModel::from(keys)));
    }

    fn open_settings(&mut self) {
        self.close_currency_picker();
        self.currency_editing = false;
        self.ui.set_currency_editing(false);
        self.note_timer.stop();
        self.announce_timer.stop();
        let (caption, tone) = self.settings_hotkey_caption();
        self.show_hotkey(&caption, tone);
        let ui = &self.ui;
        ui.set_launch_at_login(win::is_launch_at_login(&self.profile));
        ui.set_theme_index(self.settings.theme.index());
        ui.set_settings_note(SharedString::new());
        ui.set_currency(self.settings.currency.as_str().into());
        self.show_resting_caption();
        let ui = &self.ui;
        ui.set_number_format_index(self.settings.number_format_index());
        self.show_rates_info();
        ui.set_updating_rates(self.calc.is_fetching());
        self.show_apps_info();
        ui.set_scanning_apps(self.scanning);
        ui.set_version(env!("CARGO_PKG_VERSION").into());
        ui.set_settings_open(true);
        self.fit();
        if let Some(code) = self.pending_currency.clone() {
            self.ui.set_currency(code.as_str().into());
            self.currency_edited(&code);
        }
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

    /// Follows the default-currency field as it is typed into. Typing
    /// saves nothing: it finds codes and names, and says what is wrong with a
    /// three-letter code that is not a currency.
    fn currency_typed(&mut self, typed: &str) {
        let text = settings::currency_query(typed);
        if text != typed {
            self.ui.set_currency(text.as_str().into());
        }
        self.currency_editing = !text.trim().eq_ignore_ascii_case(&self.settings.currency);
        self.ui.set_currency_editing(self.currency_editing);
        self.offer_currencies();
        if !self.currency_editing && self.calc.has_rates() {
            self.currency_error_said.clear();
            self.show_resting_caption();
            return;
        }
        let saved = self.settings.currency.clone();
        let code = text.trim().to_ascii_uppercase();
        let three_letters = code.len() == 3 && code.chars().all(|c| c.is_ascii_alphabetic());
        let found = self.ui.get_currency_picking();
        let offline = !self.calc.has_rates() && (found || !text.trim().is_empty());
        let (caption, invalid) = if offline {
            (
                self.rates_wait_caption().unwrap_or_default().to_string(),
                false,
            )
        } else if found || !self.currency_editing {
            (self.currency_help(), false)
        } else if (three_letters && self.calc.has_rates() && !self.calc.has_rate(&code))
            || text.trim().chars().count() > 3
        {
            // A code the rates lack and a name that matches nothing are the
            // same miss to the user, with the way out. The entry is in the
            // field beside it; the announcement names it.
            (
                "No currency matches \u{00B7} try a name or code".to_string(),
                true,
            )
        } else {
            (
                format!("Type a currency name or 3-letter code \u{00B7} still using {saved}"),
                false,
            )
        };
        // One caption for the same choice, open or closed: what Enter saves,
        // and that Escape keeps the code in effect. An error says what is
        // still in effect.
        let note = if invalid || offline {
            format!(" \u{00B7} still using {saved}")
        } else if found && self.currency_editing {
            format!(" \u{00B7} Esc keeps {saved}")
        } else {
            String::new()
        };
        if !invalid {
            self.currency_error_said.clear();
        } else {
            self.announce_currency_miss(text.trim(), format!("{caption}{note}"), &note);
        }
        self.ui.set_currency_invalid(invalid);
        self.ui.set_currency_warn(false);
        self.ui.set_currency_status(caption.into());
        self.ui.set_currency_note(note.into());
    }

    /// Leaves the field. What the caption says Enter would take is taken
    /// only when it is exactly what is typed; anything else puts back the
    /// code in effect, as Escape does.
    fn currency_left(&mut self) {
        use slint::Model;
        let highlighted = self
            .ui
            .get_currency_picking()
            .then(|| {
                self.ui
                    .get_currency_options()
                    .row_data(self.ui.get_currency_pick().max(0) as usize)
            })
            .flatten()
            .map(|option| option.code.to_string());
        self.close_currency_picker();
        if !self.currency_editing {
            self.show_resting_caption();
            return;
        }
        let typed = self.ui.get_currency().to_string();
        let code = typed.trim().to_ascii_uppercase();
        let taken = match highlighted {
            Some(choice) if choice == code && self.can_save_currency(&code) => code,
            None if self.can_save_currency(&code) => code,
            _ => self.settings.currency.clone(),
        };
        self.ui.set_currency(taken.as_str().into());
        self.currency_edited(&taken);
        if taken == self.settings.currency {
            self.show_resting_caption();
        }
    }

    /// Commits a code to the default currency: saved when it is known, and
    /// held until rates arrive when there are none to check it against.
    fn currency_edited(&mut self, typed: &str) {
        self.currency_editing = false;
        self.ui.set_currency_editing(false);
        let text = settings::currency_text(typed);
        if text != typed {
            self.ui.set_currency(text.as_str().into());
        }
        if text == self.settings.currency {
            self.pending_currency = None;
            self.currency_error_said.clear();
            self.show_resting_caption();
            return;
        }
        let entry = settings::currency_entry(&text, |code| self.calc.has_rate(code));
        // Without rates there is nothing to check a code against: it waits.
        let waiting = !self.calc.has_rates() && matches!(entry, CurrencyEntry::Known(_));
        self.pending_currency = match &entry {
            CurrencyEntry::Known(code) if waiting => Some(code.clone()),
            CurrencyEntry::Unknown(code) => Some(code.clone()),
            _ => None,
        };
        if let CurrencyEntry::Known(code) = &entry {
            if !waiting && *code != self.settings.currency {
                self.settings.currency = code.clone();
                self.save_settings();
                self.calc
                    .configure(&self.settings.currency, &self.settings.number_format);
            }
        }
        // Described after any change, so the caption names the code in effect.
        let saved = &self.settings.currency;
        let (caption, invalid) = match &entry {
            _ if waiting && self.calc.is_fetching() => (
                format!("Waiting for exchange rates \u{00B7} still using {saved}"),
                false,
            ),
            _ if waiting => (
                format!("Update exchange rates to check {text} \u{00B7} still using {saved}"),
                false,
            ),
            CurrencyEntry::Unknown(_) => (
                "No currency matches \u{00B7} try a name or code".to_string(),
                true,
            ),
            CurrencyEntry::Incomplete => (
                format!("Type a currency name or 3-letter code \u{00B7} still using {saved}"),
                false,
            ),
            CurrencyEntry::Known(_) => (self.currency_help(), false),
        };
        // An error keeps what is still in effect apart, in a quieter voice.
        let note = if invalid {
            format!(" \u{00B7} still using {saved}")
        } else {
            String::new()
        };
        if !invalid {
            self.currency_error_said.clear();
        } else {
            self.announce_currency_miss(&text, format!("{caption}{note}"), &note);
        }
        self.ui.set_currency_invalid(invalid);
        self.ui.set_currency_warn(false);
        self.ui.set_currency_status(caption.into());
        self.ui.set_currency_note(note.into());
    }

    /// Says that `entry` matches no currency, naming it, since the caption
    /// shown beside the field does not. The same miss for the same entry
    /// (ignoring case and spaces at the ends) is said once; a changed entry
    /// is said again. It is said only if, when its turn comes, the field
    /// still holds that entry and still shows that error.
    fn announce_currency_miss(&mut self, entry: &str, shown: String, note: &str) {
        let entry = entry.trim().to_lowercase();
        let key = format!("{entry}\n{shown}");
        if key == self.currency_error_said {
            return;
        }
        self.currency_error_said = key;
        let said = format!("No currency matches \u{201C}{entry}\u{201D}. Try a name or code{note}");
        self.announce_when(said, move |app| {
            app.ui.get_settings_open()
                && app.ui.get_currency_invalid()
                && app.ui.get_currency().trim().to_lowercase() == entry
                && format!(
                    "{}{}",
                    app.ui.get_currency_status(),
                    app.ui.get_currency_note()
                ) == shown
        });
    }

    fn start_recording(&mut self) {
        if self.hotkeys.is_none() {
            let (caption, tone) = self.settings_hotkey_caption();
            self.show_hotkey(&caption, tone);
            return;
        }
        if let (Some(manager), Some(current)) = (&self.hotkeys, self.hotkey) {
            let _ = manager.unregister(current);
        }
        self.recording = true;
        self.held.clear();
        self.show_held();
        self.ui.set_recording(true);
        let caption = if self.hotkey.is_some() {
            format!(
                "Press the new shortcut \u{00B7} Esc keeps {}",
                self.settings.hotkey
            )
        } else {
            "Press the new shortcut \u{00B7} Esc cancels".to_string()
        };
        self.show_hotkey(&caption, Tone::Neutral);
    }

    /// Ends recording, keeping the old hotkey unless `new_label` registers.
    fn stop_recording(&mut self, new_label: Option<String>) {
        self.recording = false;
        self.held.clear();
        self.ui.set_recording(false);
        let Some(manager) = &self.hotkeys else { return };
        let (mut status, mut tone) = self.settings_hotkey_caption();
        let mut registered_new = false;
        let mut rejected = None;
        if let Some(label) = new_label {
            match hotkey::parse(&label) {
                Some(new_key) if manager.register(new_key).is_ok() => {
                    registered_new = true;
                    self.hotkey = Some(new_key);
                    self.settings.hotkey = label;
                    if self.save_settings() {
                        tone = Tone::Neutral;
                        status = format!("Saved: {} now opens Asyar Light", self.settings.hotkey);
                    } else {
                        tone = Tone::Warn;
                        status = format!(
                            "{} works until you quit \u{00B7} couldn\u{2019}t save it",
                            self.settings.hotkey
                        );
                    }
                }
                _ => {
                    tone = Tone::Warn;
                    status = format!("{label} is in use by another app");
                    rejected = Some(label);
                }
            }
        }
        if !registered_new {
            // Recording unregistered the old hotkey; put it back, and say so
            // if that no longer works.
            if let Some(old) = self.hotkey {
                if manager.register(old).is_err() {
                    self.hotkey = None;
                    tone = Tone::Warn;
                    status = format!(
                        "{} could not be turned back on \u{00B7} choose another",
                        self.settings.hotkey
                    );
                } else if let Some(label) = rejected {
                    status = format!(
                        "{label} is in use \u{00B7} still using {}",
                        self.settings.hotkey
                    );
                }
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
    ui.on_scroll_to(|fraction| run(move |app| app.scroll_to(fraction)));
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
            match win::set_launch_at_login(on, &exe, &app.profile) {
                Ok(()) => app.ui.set_settings_note(SharedString::new()),
                Err(e) => {
                    log::warn!("launch at login: {e}");
                    let actual = win::is_launch_at_login(&app.profile);
                    app.ui.set_launch_at_login(actual);
                    let state = if actual { "on" } else { "off" };
                    app.ui.set_settings_note(
                        format!(
                            "Windows didn\u{2019}t allow the sign-in change \u{00B7} still {state}"
                        )
                        .into(),
                    );
                }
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
        run(move |app| {
            app.currency_list_closed = false;
            app.currency_typed(&text);
        })
    });
    ui.on_currency_chosen(|code| {
        let code = code.to_string();
        run(move |app| {
            if !app.can_save_currency(&code) {
                return;
            }
            app.ui.set_currency(code.as_str().into());
            app.currency_edited(&code);
            app.close_currency_picker();
        })
    });
    ui.on_currency_cancelled(|| {
        run(|app| {
            let saved = app.settings.currency.clone();
            app.ui.set_currency(saved.as_str().into());
            app.currency_edited(&saved);
            app.close_currency_picker();
            app.show_resting_caption();
        })
    });
    ui.on_currency_left(|| run(|app| app.currency_left()));
    ui.on_currency_opened(|| run(|app| app.open_currency_picker()));
    ui.on_currency_highlighted(|index| {
        run(move |app| {
            use slint::Model;
            let options = app.ui.get_currency_options();
            if let Some(option) = options.row_data(index.max(0) as usize) {
                app.ui
                    .set_currency_can_save(app.can_save_currency(&option.code));
                let said = format!(
                    "{}, {}, {} of {}",
                    option.code,
                    option.name,
                    index + 1,
                    options.row_count()
                );
                let (code, total, list) = (
                    option.code.clone(),
                    options.row_count(),
                    app.currency_list.get(),
                );
                app.announce_when(said, move |app| {
                    let options = app.ui.get_currency_options();
                    app.ui.get_currency_picking()
                        && app.currency_list.get() == list
                        && app.ui.get_currency_pick() == index
                        && options.row_count() == total
                        && options
                            .row_data(index.max(0) as usize)
                            .is_some_and(|now| now.code == code)
                });
            }
        })
    });
    ui.on_currency_dismissed(|| run(|app| app.dismiss_currency_picker()));
    ui.on_currency_submitted(|| run(|app| app.submit_currency()));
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
            app.show_apps_info();
            app.ui.set_scanning_apps(app.scanning);
        })
    });
    ui.on_refresh_rates(|| {
        run(|app| {
            app.rates_failed = false;
            app.calc.refresh_in_background(true, |result| {
                run_from_any_thread(move |app| app.on_rates(result.is_ok()))
            });
            app.show_rates_info();
            app.ui.set_updating_rates(app.calc.is_fetching());
            app.recheck_currency();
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
    calc.refresh_in_background(false, |result| {
        run_from_any_thread(move |app| app.on_rates(result.is_ok()))
    });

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
        copied: None,
        note_timer: slint::Timer::default(),
        currency_editing: false,
        currency_error_said: String::new(),
        currency_list: std::cell::Cell::new(0),
        currency_list_closed: false,
        shown_note: String::new(),
        announce_timer: slint::Timer::default(),
        pending_currency: None,
        note_fix: false,
        copy_count: 0,
        scan_failed: false,
        rates_failed: false,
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
    fn short_queries_do_not_offer_commands_before_apps_are_known() {
        let settings = Item::Command(Command::Settings);
        assert!(is_weak_command(&settings, "co"));
        assert!(is_weak_command(&settings, " set "));
        assert!(!is_weak_command(&settings, "sett"));
        assert!(!is_weak_command(&settings, "settings"));
    }

    #[test]
    fn the_window_narrows_to_fit_a_small_work_area() {
        assert_eq!(fit_width(720.0, 1920.0), 720.0);
        // 1280px at 200%: 640 logical, 16px clear each side.
        assert_eq!(fit_width(720.0, 640.0), 608.0);
        assert_eq!(fit_width(720.0, 500.0), 480.0);
        assert_eq!(fit_width(720.0, 400.0), 400.0);
    }

    #[test]
    fn contrast_palettes_are_read_as_light_or_dark() {
        // "Night sky" and "Aquatic" draw on near-black; "Desert" on near-white.
        assert!(is_dark_rgb(0x000000));
        assert!(is_dark_rgb(0x202020));
        assert!(!is_dark_rgb(0xfffaef));
        assert!(!is_dark_rgb(0xffffff));
    }

    const M: ListMetrics = ListMetrics {
        max_rows: usize::MAX,
        room: 412.0,
        row: 48.0,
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
    fn compact_search_shows_five_results_and_scrolls_to_the_rest() {
        let compact = ListMetrics { max_rows: 5, ..M };
        let items = apps(20);
        assert_eq!(scroll_thumb(&apps(6), 0, compact), (5.0 / 6.0, 0.0));
        assert_eq!(scroll_thumb(&apps(6), 1, compact).1, 1.0);
        assert_eq!(page_at(&items, 0, compact), Page { whole: 5, drawn: 5 });
        assert_eq!(last_page_offset(&items, compact), 15);
        assert_eq!(scroll_offset(0, 5, &items, compact), 1);
        assert_eq!(page_at(&items, 15, compact).whole, 5);
        assert_eq!(page_at(&apps(2), 0, compact).whole, 2);
        let mut mixed = vec![answer("4")];
        mixed.extend(apps(10));
        assert_eq!(page_at(&mixed, 0, compact).drawn, 5);
    }

    #[test]
    fn eight_results_fit_the_list() {
        assert_eq!(rows_that_fit(&apps(20), 0, M), 8);
        assert_eq!(rows_that_fit(&apps(3), 0, M), 3);
        assert_eq!(rows_that_fit(&apps(20), 15, M), 5);
        assert_eq!(rows_that_fit(&[], 0, M), 0);
    }

    #[test]
    fn space_left_over_shows_the_top_of_the_next_row() {
        // Eight rows are 384px, with 28 over: the ninth is drawn there, cut off.
        let plain = page_at(&apps(20), 0, M);
        assert_eq!((plain.whole, plain.drawn), (8, 9));
        // An answer is a row like any other.
        let mut items = vec![answer("4")];
        items.extend(apps(20));
        assert_eq!(page_at(&items, 0, M), plain);
        // Nothing more to show: nothing extra is drawn.
        let short = page_at(&apps(3), 0, M);
        assert_eq!((short.whole, short.drawn), (3, 3));
    }

    #[test]
    fn a_row_too_tall_for_the_list_is_still_shown() {
        let cramped = ListMetrics { room: 40.0, ..M };
        assert_eq!(rows_that_fit(&apps(5), 0, cramped), 1);
    }

    #[test]
    fn the_thumb_follows_the_list_by_height() {
        // Everything fits: no thumb.
        assert_eq!(scroll_thumb(&apps(8), 0, M), (1.0, 0.0));
        assert_eq!(scroll_thumb(&[], 0, M), (1.0, 0.0));
        // Twenty rows are 960px tall; 412 of them are on screen.
        let (share, top) = scroll_thumb(&apps(20), 0, M);
        assert!((share - 412.0 / 960.0).abs() < 1e-4);
        assert_eq!(top, 0.0);
        assert_eq!(scroll_thumb(&apps(20), 6, M).1, 0.5);
        assert_eq!(scroll_thumb(&apps(20), 12, M).1, 1.0);
    }

    #[test]
    fn an_empty_list_explains_itself() {
        let title = |query, scanning| empty_note(query, scanning, Rates::Loaded).title;
        assert_eq!(title("zz", true), "Finding your apps\u{2026}");
        assert_eq!(title("zz", false), "No results for \u{201C}zz\u{201D}");
    }

    #[test]
    fn money_without_rates_is_explained() {
        let missing = empty_note("50 eur", false, Rates::Missing);
        assert_eq!(missing.title, "Exchange rates aren\u{2019}t loaded yet");
        let loading = empty_note("50 eur", false, Rates::Downloading);
        assert!(loading.detail.starts_with("Downloading"));
        let shorthand = empty_note("$1k in iqd", false, Rates::Missing);
        assert_eq!(shorthand.title, missing.title);
        // Not a currency the calculator knows: a typo, not missing rates.
        let typo = empty_note("50 xyz", false, Rates::Missing);
        assert!(typo.title.starts_with("No results"));
        let loaded = empty_note("50 eur", false, Rates::Loaded);
        assert!(loaded.title.starts_with("No results"));
    }

    #[test]
    fn a_default_without_a_rate_is_named() {
        let without = |default, example| Rates::LoadedWithout {
            default,
            example: Some(example),
        };
        let note = empty_note("50 eur", false, without("USD", "GBP"));
        assert_eq!(
            note.title,
            "No exchange rate for USD, your default currency"
        );
        assert_eq!(note.detail, "Try \u{201C}50 EUR to GBP\u{201D}");
        assert_eq!(note.action, "Change default");
        assert_eq!(
            note.spoken_description(),
            "No exchange rate for USD, your default currency. Try \u{201C}50 EUR to GBP\u{201D}. Press Enter to change your default currency"
        );
        // A query that names its own target is not blamed on the default.
        let named = empty_note("50 eur to xyz", false, without("USD", "GBP"));
        assert!(named.title.starts_with("No results"));
        // Not money: the usual miss.
        let apps = empty_note("zzqxv", false, without("USD", "GBP"));
        assert!(apps.title.starts_with("No results"));
    }

    #[test]
    fn the_example_target_can_be_converted() {
        let all = |_: &str| true;
        // Neither the missing default nor the code asked about.
        assert_eq!(example_target("50 eur", "USD", all), Some("GBP"));
        assert_eq!(example_target("50 gbp", "EUR", all), Some("USD"));
        // A symbol names its currency too.
        assert_eq!(example_target("\u{20AC}50", "VEF", all), Some("USD"));
        // Attached codes are accepted by the calculator regardless of case.
        assert_eq!(example_target("50eur", "VEF", all), Some("USD"));
        assert_eq!(example_target("50eUr", "VEF", all), Some("USD"));
        // Nothing to suggest when the rates carry none of them.
        assert_eq!(example_target("50 eur", "VEF", |_: &str| false), None);
        // Only a code the rates carry.
        let no_gbp = |code: &str| code != "GBP";
        assert_eq!(example_target("50 eur", "USD", no_gbp), Some("JPY"));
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
            "120 USD to EUR \u{00B7} rates fetched 5 h ago",
        );
        assert_eq!(money.expression, "120 USD to EUR");
        assert_eq!(money.meta, "rates fetched 5 h ago");
    }

    #[test]
    fn the_question_line_reads_like_a_calculator() {
        let line = |query, kind, detail| question_line(kind, &answer_lines(query, kind, detail));
        assert_eq!(
            line("128 * 4.5", CalcKind::Math, "128 * 4.5"),
            "128 \u{00D7} 4.5 ="
        );
        assert_eq!(line("5 ft to cm", CalcKind::Unit, "5 ft to cm"), "5 ft =");
        assert_eq!(
            line(
                "120 usd to eur",
                CalcKind::Currency,
                "120 USD to EUR \u{00B7} rates fetched 5 min ago"
            ),
            "120 USD \u{2248}"
        );
        // An amount with no target is left as typed.
        assert_eq!(
            line(
                "50 gbp",
                CalcKind::Currency,
                "50 GBP to USD \u{00B7} rates fetched 2 min ago"
            ),
            "50 gbp"
        );
    }

    #[test]
    fn what_an_answer_adds_is_a_caption_of_its_own() {
        let note = |query, kind, detail| answer_note(&answer_lines(query, kind, detail));
        assert_eq!(
            note(
                "120 usd to eur",
                CalcKind::Currency,
                "120 USD to EUR \u{00B7} rates fetched 5 min ago"
            ),
            "Rates fetched 5 min ago"
        );
        assert_eq!(note("128 * 4.5", CalcKind::Math, "128 * 4.5"), "");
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
            "50 GBP to USD \u{00B7} rates fetched 2 h ago",
        );
        assert_eq!(implied.expression, "50 gbp");
        assert_eq!(implied.meta, "50 GBP to USD \u{00B7} rates fetched 2 h ago");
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
            answer("4"),
            app("Paint"),
            Item::Command(Command::Settings),
            app("Notepad"),
            app("Clock"),
        ];
        for len in 0..=items.len() {
            let items = &items[..len];
            for max_rows in [0, 1, 3, 5, usize::MAX] {
                // Two rows need 96px, with half a pixel of rounding slack.
                for room in [40.0, 95.49, 95.5, 200.0, 412.0] {
                    let m = ListMetrics {
                        max_rows,
                        room,
                        ..M
                    };
                    let end = |i| i + rows_that_fit(items, i, m);
                    let last = (0..len).find(|&i| end(i) >= len).unwrap_or(0);
                    assert_eq!(last_page_offset(items, m), last);
                    for offset in (0..=len).chain([usize::MAX]) {
                        for selected in (0..=len).chain([usize::MAX]) {
                            let expected = (offset.min(selected)..len)
                                .find(|&i| selected < end(i))
                                .unwrap_or(len)
                                .min(last);
                            assert_eq!(
                                scroll_offset(offset, selected, items, m),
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
        assert_eq!(scroll_offset(0, 3, &items, M), 0);
        assert_eq!(scroll_offset(0, 8, &items, M), 1);
        assert_eq!(scroll_offset(10, 4, &items, M), 4);
        assert_eq!(scroll_offset(15, 19, &items, M), 12);
        assert_eq!(scroll_offset(0, 2, &apps(3), M), 0);
        assert_eq!(scroll_offset(0, 0, &[], M), 0);
    }

    #[test]
    fn scrolling_stops_at_the_last_full_page() {
        assert_eq!(last_page_offset(&apps(20), M), 12);
        assert_eq!(last_page_offset(&apps(8), M), 0);
        let mut items = vec![answer("4")];
        items.extend(apps(20));
        // Twenty apps after the answer: the last eight start at index 13.
        assert_eq!(last_page_offset(&items, M), 13);
        // The answer and seven apps are in view; the eighth app scrolls the list.
        assert_eq!(scroll_offset(0, 7, &items, M), 0);
        assert_eq!(scroll_offset(0, 8, &items, M), 1);
    }
}
