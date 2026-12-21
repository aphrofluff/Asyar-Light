//! Turns a query into the ordered result list: calculator answers first,
//! then apps and built-in commands ranked by the shared tiered matcher with
//! usage as the tiebreaker.

use std::collections::HashMap;

use asyar_calculator::CalcResult;
use asyar_search::{Query, Tier};
use serde::{Deserialize, Serialize};

use crate::apps::AppEntry;

/// Built-in commands, matched alongside apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Settings,
    Quit,
}

impl Command {
    pub const ALL: [Command; 2] = [Command::Settings, Command::Quit];

    pub fn id(self) -> &'static str {
        match self {
            Command::Settings => "asyar:settings",
            Command::Quit => "asyar:quit",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Command::Settings => "Asyar Light Settings",
            Command::Quit => "Quit Asyar Light",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Command::Settings => &["settings", "preferences", "options", "hotkey", "config"],
            Command::Quit => &["quit", "exit", "close"],
        }
    }
}

/// Something the user should deal with before anything else. The app pins
/// these above the list; search never returns them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The global hotkey could not be registered, so it does nothing.
    HotkeyTaken,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Calc(CalcResult),
    App { id: String, name: String },
    Command(Command),
    Notice(Notice),
}

impl Item {
    /// Key used for usage tracking. Calculator answers and notices are not tracked.
    pub fn usage_key(&self) -> Option<&str> {
        match self {
            Item::Calc(_) | Item::Notice(_) => None,
            Item::App { id, .. } => Some(id),
            Item::Command(c) => Some(c.id()),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub count: u32,
    /// Seconds since the Unix epoch.
    pub last_used: u64,
}

/// How often and how recently something was opened, decaying weekly.
pub fn frecency(usage: Option<&Usage>, now: u64) -> f32 {
    let Some(u) = usage else { return 0.0 };
    let age_days = now.saturating_sub(u.last_used) as f32 / 86_400.0;
    u.count as f32 / (1.0 + age_days / 7.0)
}

/// Shown on an empty query: the most-used apps, as many as fill the list.
pub const MAX_RECENT: usize = 8;

pub fn search(
    query: &str,
    apps: &[AppEntry],
    usage: &HashMap<String, Usage>,
    calc: Vec<CalcResult>,
    now: u64,
) -> Vec<Item> {
    let query = query.trim();
    let mut out: Vec<Item> = calc.into_iter().map(Item::Calc).collect();

    let matcher = Query::new(query);
    let rank = |id: &str, title: &str, keywords: &[&str]| {
        let f = frecency(usage.get(id), now);
        if query.is_empty() && f <= 0.0 {
            return None;
        }
        let key = matcher.classify(title, None, keywords, f, false);
        (query.is_empty() || key.tier != Tier::FrecencyOnly).then_some(key)
    };
    let mut ranked = Vec::new();
    for app in apps {
        if !matcher.could_match_title(&app.name) {
            continue;
        }
        if let Some(key) = rank(&app.id, &app.name, &[]) {
            let item = Item::App {
                id: app.id.clone(),
                name: app.name.clone(),
            };
            ranked.push((key, item));
        }
    }
    for cmd in Command::ALL {
        if let Some(key) = rank(cmd.id(), cmd.title(), cmd.keywords()) {
            ranked.push((key, Item::Command(cmd)));
        }
    }

    ranked.sort_by(|(a, _), (b, _)| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| b.frecency.total_cmp(&a.frecency))
            .then_with(|| b.fuzzy_score.cmp(&a.fuzzy_score))
            .then_with(|| a.name_lower.cmp(&b.name_lower))
    });
    // A search lists everything that matched, best first, so the count the
    // list shows is the real one. Only the home list is cut to a screenful.
    let limit = if query.is_empty() {
        MAX_RECENT
    } else {
        usize::MAX
    };
    out.extend(ranked.into_iter().take(limit).map(|(_, item)| item));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use asyar_calculator::CalcKind;

    fn app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: name.into(),
        }
    }

    fn names(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                Item::Calc(c) => format!("= {}", c.value),
                Item::App { name, .. } => name.clone(),
                Item::Command(c) => c.title().to_string(),
                Item::Notice(n) => format!("! {n:?}"),
            })
            .collect()
    }

    fn sample() -> Vec<AppEntry> {
        vec![
            app("calc", "Calculator"),
            app("code", "Visual Studio Code"),
            app("chrome", "Google Chrome"),
            app("cmd", "Command Prompt"),
        ]
    }

    #[test]
    fn prefix_beats_fuzzy_and_unmatched_apps_drop_out() {
        let r = search("chr", &sample(), &HashMap::new(), vec![], 0);
        assert_eq!(names(&r), vec!["Google Chrome"]);
        let r = search("c", &sample(), &HashMap::new(), vec![], 0);
        assert_eq!(names(&r)[0], "Calculator");
    }

    #[test]
    fn usage_breaks_ties_within_a_tier() {
        let mut usage = HashMap::new();
        usage.insert(
            "cmd".to_string(),
            Usage {
                count: 5,
                last_used: 1_000,
            },
        );
        let r = search("c", &sample(), &usage, vec![], 1_000);
        assert_eq!(names(&r)[0], "Command Prompt");
    }

    #[test]
    fn filtering_preserves_unicode_matches_and_stable_ties() {
        let apps = [
            app("prefix", "Keyboard"),
            app("first", "K"),
            app("miss", "Calendar"),
            app("second", "K"),
            app("fuzzy", "Task Manager"),
        ];
        let items = search(" k ", &apps, &HashMap::new(), vec![], 0);
        let ids: Vec<_> = items.iter().filter_map(Item::usage_key).collect();
        assert_eq!(
            ids,
            ["first", "second", "prefix", "fuzzy", "asyar:settings"]
        );
    }

    #[test]
    fn title_matches_outrank_both_commands_matched_by_keyword() {
        let usage = HashMap::from([(
            Command::Quit.id().to_owned(),
            Usage {
                count: 5,
                last_used: 1_000,
            },
        )]);
        // Neither command title contains a c.
        let items = search("C", &[app("arc", "Arc")], &usage, vec![], 1_000);
        let ids: Vec<_> = items.iter().filter_map(Item::usage_key).collect();
        assert_eq!(ids, ["arc", "asyar:quit", "asyar:settings"]);
    }

    #[test]
    fn empty_query_lists_only_used_items() {
        assert!(search("", &sample(), &HashMap::new(), vec![], 0).is_empty());
        let mut usage = HashMap::new();
        usage.insert(
            "code".to_string(),
            Usage {
                count: 1,
                last_used: 0,
            },
        );
        assert_eq!(
            names(&search("  ", &sample(), &usage, vec![], 0)),
            vec!["Visual Studio Code"]
        );
    }

    #[test]
    fn calculator_answers_come_first() {
        let calc = vec![CalcResult::new("4", "2+2", CalcKind::Math)];
        let r = search("2+2", &sample(), &HashMap::new(), calc, 0);
        assert_eq!(names(&r), vec!["= 4"]);
    }

    #[test]
    fn commands_match_by_keyword() {
        let r = search("preferences", &sample(), &HashMap::new(), vec![], 0);
        assert_eq!(r, vec![Item::Command(Command::Settings)]);
        let r = search("quit", &[], &HashMap::new(), vec![], 0);
        assert_eq!(r, vec![Item::Command(Command::Quit)]);
    }

    #[test]
    fn frecency_decays_with_age() {
        let u = Usage {
            count: 7,
            last_used: 0,
        };
        assert_eq!(frecency(Some(&u), 0), 7.0);
        assert!((frecency(Some(&u), 7 * 86_400) - 3.5).abs() < 1e-4);
        assert_eq!(frecency(None, 0), 0.0);
    }

    #[test]
    fn every_match_is_listed() {
        let many: Vec<AppEntry> = (0..120)
            .map(|i| app(&format!("a{i}"), &format!("App {i}")))
            .collect();
        assert_eq!(search("app", &many, &HashMap::new(), vec![], 0).len(), 120);
    }

    /// Time ranking alone, including result construction, on the local app list.
    #[test]
    #[ignore = "benchmarks the real Start menu in release mode"]
    fn benchmark_search() {
        use std::hint::black_box;
        use std::time::Instant;

        crate::apps::init_com_for_thread();
        let apps = crate::apps::enumerate().expect("Apps folder enumeration");
        assert!(!apps.is_empty());
        let used = Usage {
            count: 1,
            last_used: 0,
        };
        let usage: HashMap<_, _> = apps
            .iter()
            .step_by(10)
            .map(|app| (app.id.clone(), used))
            .collect();
        println!("{} apps", apps.len());
        for query in [
            "c",
            "ch",
            "chr",
            "chrome",
            "vsc",
            "calc",
            "preferences",
            "zqxv",
        ] {
            let run = || search(black_box(query), &apps, &usage, vec![], 1_000);
            let count = run().len();
            let mut samples = [0; 11];
            for sample in &mut samples {
                let start = Instant::now();
                for _ in 0..100 {
                    black_box(run());
                }
                *sample = start.elapsed().as_nanos() / 100;
            }
            samples.sort_unstable();
            println!("{query:12} {count:4} results  {:8} ns/search", samples[5]);
        }
    }

    #[test]
    fn the_home_list_is_one_screenful() {
        let many: Vec<AppEntry> = (0..20)
            .map(|i| app(&format!("a{i}"), &format!("App {i}")))
            .collect();
        let usage: HashMap<String, Usage> = many
            .iter()
            .map(|a| {
                let used = Usage {
                    count: 1,
                    last_used: 0,
                };
                (a.id.clone(), used)
            })
            .collect();
        assert_eq!(search("", &many, &usage, vec![], 0).len(), MAX_RECENT);
    }
}
