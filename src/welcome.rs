//! The welcome tour: what a new user sees on the first launch of the IDE.
//!
//! One editor tab, drawn to `design/welcome-tour.html`: a step rail on the
//! left, one calm column per step on the right, Back / Next underneath. Eight
//! steps teach mini-ork by doing — the agents found on this computer, the
//! colour mode and daily spend limit, ticket trackers, GitHub, project folders,
//! epics, how a verdict is reached, then a replayed run — and the view after
//! the last step maps every area of mini-ork onto the page that holds it.
//!
//! Every control is real. A choice runs the mini-ork command the matching page
//! would run (`features set-env`, `pm add` in a terminal, `init`), or writes
//! the one Zed setting the user just picked. The tour keeps no second copy of
//! anything mini-ork owns; it remembers only its own progress, in
//! `~/.config/mini-ork/welcome.json` (`MINI_ORK_WELCOME_FILE` overrides it).
//!
//! It opens by itself once: on the first launch with no progress file, in the
//! first window. After that only the `mini_ork: welcome tour` action opens it.
//! `MINI_ORK_WELCOME=0` keeps it closed, for smoke instances.

use std::{
    collections::BTreeMap,
    io::{BufRead as _, BufReader},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Render, ScrollHandle, SharedString, Stateful, Task, WeakEntity, Window, actions, point, rgb,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings::update_settings_file;
use theme::ActiveTheme as _;
use ui::prelude::*;
use workspace::{
    Workspace,
    item::{Item, TabContentParams},
};

use crate::{
    board, projects,
    palette::{self as p, c},
    store::{self, BoardStore, Origin},
};

actions!(
    mini_ork,
    [
        /// Opens the mini-ork welcome tour.
        WelcomeTour
    ]
);

struct Step {
    title: &'static str,
    icon: IconName,
}

const STEPS: [Step; 8] = [
    Step { title: "Choose your agents", icon: IconName::UserGroup },
    Step { title: "Personalize", icon: IconName::Settings },
    Step { title: "Connect ticket tracker", icon: IconName::ListTodo },
    Step { title: "Connect GitHub", icon: IconName::Github },
    Step { title: "Choose folders", icon: IconName::Folder },
    Step { title: "Organize your work", icon: IconName::ListTree },
    Step { title: "Proof and memory", icon: IconName::CheckDouble },
    Step { title: "Watch a run", icon: IconName::PlayOutlined },
];

const FOLDERS_STEP: usize = 4;
const DEMO_STEP: usize = 7;
/// The view after the last step: every area of mini-ork and where it lives.
const EXPLORE: usize = STEPS.len();

/// Agents a run can hand a step to: (label, lane for the mark, executable, the
/// lane `mini-ork providers use` sets when the agent is picked). `None` means
/// no mini-ork lane drives that agent yet, so it can be shown but not picked.
const AGENTS: [(&str, &str, &str, Option<&str>); 4] = [
    ("Claude Code", "opus", "claude", Some("sonnet")),
    ("Codex", "codex", "codex", Some("codex")),
    ("OpenCode", "opencode", "opencode", Some("opencode")),
    ("Gemini CLI", "gemini", "gemini", None),
];

/// Which row of [`AGENTS`] a role's lane belongs to, if any.
fn agent_of(lane: &str) -> Option<usize> {
    match lane {
        "sonnet" | "opus" | "haiku" | "anthropic_api" => Some(0),
        "codex" => Some(1),
        "opencode" => Some(2),
        _ => None,
    }
}

/// The effective role → lane map from `mini-ork providers roles --json`, or
/// `None` when this mini-ork predates the verb or the project has no home —
/// the tour then links to Agents and cost instead of offering a choice.
async fn fetch_roles(bin: PathBuf, home: PathBuf) -> Option<BTreeMap<String, String>> {
    let output = util::command::new_command(&bin)
        .args(["providers", "roles", "--json", "--home"])
        .arg(&home)
        .env("MINI_ORK_HOME", &home)
        .env_remove("MINI_ORK_VENV_ACTIVE")
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    let lanes = value.get("lanes")?.as_object()?;
    Some(lanes.iter().filter_map(|(role, lane)| Some((role.clone(), lane.as_str()?.to_string()))).collect())
}

/// Daily spend limits the tour offers; `None` drops the limit.
const BUDGETS: [Option<u32>; 4] = [Some(10), Some(25), Some(50), None];
const BUDGET_ENV: &str = "MO_DAILY_BUDGET_USD";

/// The replayed run of step 8: stage, who did it, what it found, how long.
const DEMO: [(&str, &str, &str, &str); 5] = [
    ("Plan", "Claude Code", "3 changes: a retry policy, use it in deliver(), and a test that fails today.", "48s"),
    ("Build", "Codex", "Edited 4 files, +112 −9.", "3m 02s"),
    ("Check", "Your tests", "38 passed on the change. The new test fails without it.", "1m 20s"),
    ("Review", "Claude Code", "A different family from the author read the diff: no findings.", "54s"),
    ("Deliver", "mini-ork", "Opened pull request #214 and linked it to LIN-482.", "8s"),
];
const DEMO_TICK: Duration = Duration::from_millis(1100);

static OPENED_THIS_LAUNCH: AtomicBool = AtomicBool::new(false);

// ── progress ───────────────────────────────────────────────────────────────

#[derive(Clone, Default, Serialize, Deserialize)]
struct Progress {
    #[serde(default)]
    step: usize,
    #[serde(default)]
    seen: Vec<usize>,
    #[serde(default)]
    done: bool,
}

fn progress_file() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MINI_ORK_WELCOME_FILE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/mini-ork/welcome.json"))
}

fn read_progress() -> Progress {
    progress_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_progress(progress: &Progress) {
    let Some(file) = progress_file() else {
        return;
    };
    let result = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| serde_json::to_string_pretty(progress).map_err(std::io::Error::other))
        .and_then(|text| std::fs::write(&file, text));
    if let Err(error) = result {
        log::warn!("mini-ork welcome: cannot save progress to {}: {error}", file.display());
    }
}

// ── what is on this computer ───────────────────────────────────────────────

fn on_path(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(bin)).find(|candidate| candidate.is_file())
}

#[derive(Clone)]
enum GitHub {
    Checking,
    SignedIn(String),
    SignedOut,
    NoCli,
}

/// `gh auth status` answers without a network call when nobody is signed in,
/// and names the account when someone is.
async fn probe_github() -> GitHub {
    if on_path("gh").is_none() {
        return GitHub::NoCli;
    }
    let Ok(output) = util::command::new_command("gh").args(["auth", "status"]).output().await else {
        return GitHub::NoCli;
    };
    if !output.status.success() {
        return GitHub::SignedOut;
    }
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let account = text
        .split("account ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or("GitHub")
        .to_string();
    GitHub::SignedIn(account)
}

#[derive(Clone)]
struct Folder {
    path: PathBuf,
    sources: Vec<&'static str>,
    ready: bool,
    picked: bool,
}

/// Session files under `root`, newest first, at most `depth` levels down.
fn session_files(root: &Path, depth: usize, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if depth > 0 {
                session_files(&path, depth - 1, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "jsonl") {
            if let Ok(modified) = meta.modified() {
                out.push((path, modified));
            }
        }
    }
}

/// The folder a Claude Code or Codex session ran in: the first `cwd` among
/// its opening records (`payload.cwd` in Codex's session header).
fn session_cwd(file: &Path) -> Option<PathBuf> {
    let reader = BufReader::new(std::fs::File::open(file).ok()?);
    reader.lines().take(12).map_while(Result::ok).find_map(|line| {
        let record: Value = serde_json::from_str(&line).ok()?;
        let cwd = record.get("cwd").or_else(|| record.pointer("/payload/cwd"))?.as_str()?;
        Some(PathBuf::from(cwd))
    })
}

/// A folder worth offering: a git checkout that is not a scratch or worktree
/// directory an agent made for itself.
fn is_project(path: &Path, home: &Path) -> bool {
    let text = path.to_string_lossy();
    let scratch = ["/var/folders/", "/private/", "/tmp/", "worktrees/", "/.claude/", "/.codex/"];
    path != home && !scratch.iter().any(|s| text.contains(s)) && path.join(".git").exists()
}

/// Recent project folders from the agents' own history, newest first, with
/// the folders mini-ork already knows.
fn recent_folders() -> Vec<Folder> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let mut found: BTreeMap<PathBuf, (SystemTime, Vec<&'static str>)> = BTreeMap::new();
    for (root, depth, source) in [(".claude/projects", 1, "Claude Code"), (".codex/sessions", 3, "Codex")] {
        let mut files = Vec::new();
        session_files(&home.join(root), depth, &mut files);
        files.sort_by(|a, b| b.1.cmp(&a.1));
        for (file, modified) in files.into_iter().take(80) {
            let Some(cwd) = session_cwd(&file) else {
                continue;
            };
            let entry = found.entry(cwd).or_insert((modified, Vec::new()));
            entry.0 = entry.0.max(modified);
            if !entry.1.contains(&source) {
                entry.1.push(source);
            }
        }
    }
    for root in projects::known() {
        found.entry(root).or_insert((SystemTime::UNIX_EPOCH, vec!["mini-ork"]));
    }
    let mut folders: Vec<(SystemTime, Folder)> = found
        .into_iter()
        .filter(|(path, _)| is_project(path, &home))
        .map(|(path, (modified, sources))| {
            let ready = path.join(".mini-ork").is_dir();
            (modified, Folder { path, sources, ready, picked: false })
        })
        .collect();
    folders.sort_by(|a, b| b.0.cmp(&a.0));
    folders.into_iter().take(10).map(|(_, folder)| folder).collect()
}

fn short_path(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && text.starts_with(&home) => format!("~{}", &text[home.len()..]),
        _ => text,
    }
}

fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

// ── opening ────────────────────────────────────────────────────────────────

/// Hook every new workspace: register the action, and open the tour in the
/// first window of a launch that has no progress file yet.
pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        workspace.register_action(|_, _: &WelcomeTour, window, cx| {
            let workspace = cx.entity();
            window.defer(cx, move |window, cx| open(&workspace, window, cx));
        });
        let quiet = std::env::var("MINI_ORK_WELCOME").as_deref() == Ok("0");
        let first_run = progress_file().is_some_and(|file| !file.exists());
        if !quiet && first_run && !OPENED_THIS_LAUNCH.swap(true, Ordering::SeqCst) {
            let workspace = cx.entity();
            window.defer(cx, move |window, cx| open(&workspace, window, cx));
        }
    })
    .detach();
}

/// Open the tour, or bring it forward when it is already open.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    workspace.update(cx, |workspace, cx| {
        let existing = workspace.items_of_type::<Welcome>(cx).next();
        if let Some(existing) = existing {
            workspace.activate_item(&existing, true, true, window, cx);
            return;
        }
        let weak = cx.entity().downgrade();
        let tab = cx.new(|cx| Welcome::new(weak, cx));
        workspace.add_item_to_active_pane(Box::new(tab), None, true, window, cx);
    });
}

// ── the tab ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    System,
    Dark,
    Light,
}

pub struct Welcome {
    workspace: WeakEntity<Workspace>,
    step: usize,
    progress: Progress,
    /// `Some(path)` when the agent's executable is on `PATH`; `None` until the
    /// first look finishes.
    agents: Option<Vec<Option<PathBuf>>>,
    /// The project's role → lane map; `None` until read, or when the engine
    /// has no `providers roles` verb.
    roles: Option<BTreeMap<String, String>>,
    github: GitHub,
    folders: Option<Vec<Folder>>,
    folder_note: Option<String>,
    trackers: Vec<&'static str>,
    terminal_note: Option<String>,
    mode: Option<Mode>,
    budget: Option<Option<u32>>,
    demo_done: usize,
    demo_finished: bool,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _demo: Task<()>,
    _roles: Task<()>,
    _probes: Vec<Task<()>>,
}

impl Welcome {
    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        let progress = read_progress();
        // Write at once: the file's existence is what keeps the tour from
        // opening itself again on the next launch.
        write_progress(&progress);
        let step = if progress.done { EXPLORE } else { progress.step.min(EXPLORE) };
        let mut this = Self {
            workspace,
            step,
            progress,
            agents: None,
            roles: None,
            github: GitHub::Checking,
            folders: None,
            folder_note: None,
            trackers: Vec::new(),
            terminal_note: None,
            mode: None,
            budget: None,
            demo_done: 0,
            demo_finished: false,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _demo: Task::ready(()),
            _roles: Task::ready(()),
            _probes: Vec::new(),
        };
        this.check_agents(cx);
        this.read_roles(Duration::ZERO, cx);
        this.check_github(cx);
        this.find_folders(cx);
        if step == DEMO_STEP {
            this.play_demo(cx);
        }
        this
    }

    /// The engine and home this window's board reads, when it has a project.
    fn store_paths(&self, cx: &App) -> Option<(PathBuf, PathBuf)> {
        let workspace = self.workspace.upgrade()?;
        let store = BoardStore::for_workspace(&workspace, cx)?;
        let store = store.read(cx);
        Some((store.bin.clone(), store.home.clone()?))
    }

    /// Read the role map, after `delay` — long enough, after a pick, for the
    /// `providers use` the pick ran to have written the overlay.
    fn read_roles(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some((bin, home)) = self.store_paths(cx) else {
            return;
        };
        self._roles = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let roles = cx.background_spawn(fetch_roles(bin, home)).await;
            this.update(cx, |this, cx| {
                this.roles = roles;
                cx.notify();
            })
            .ok();
        });
    }

    /// Make `lane` write the code in new runs: `providers use` sets the
    /// `implementer` and `worker` roles in this user's lane overlay.
    fn use_agent(&mut self, lane: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.perform(json!({ "cli": ["providers", "use", lane] }), window, cx);
        if let Some(roles) = self.roles.as_mut() {
            roles.insert("implementer".into(), lane.into());
            roles.insert("worker".into(), lane.into());
        }
        self.read_roles(Duration::from_secs(2), cx);
        cx.notify();
    }

    fn check_agents(&mut self, cx: &mut Context<Self>) {
        self.agents = None;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { AGENTS.iter().map(|(_, _, bin, _)| on_path(bin)).collect::<Vec<_>>() })
                .await;
            this.update(cx, |this, cx| {
                this.agents = Some(found);
                cx.notify();
            })
            .ok();
        });
        self._probes.push(task);
    }

    fn check_github(&mut self, cx: &mut Context<Self>) {
        self.github = GitHub::Checking;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let state = cx.background_spawn(probe_github()).await;
            this.update(cx, |this, cx| {
                this.github = state;
                cx.notify();
            })
            .ok();
        });
        self._probes.push(task);
    }

    fn find_folders(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let folders = cx.background_spawn(async move { recent_folders() }).await;
            this.update(cx, |this, cx| {
                this.folders = Some(folders);
                cx.notify();
            })
            .ok();
        });
        self._probes.push(task);
    }

    /// Carry out a page action exactly as a page button would.
    fn perform(&self, action: Value, window: &mut Window, cx: &mut App) {
        if let Some(workspace) = self.workspace.upgrade() {
            store::perform(&action, &workspace, Origin::Page(WeakEntity::new_invalid()), window, cx);
        }
    }

    fn go(&mut self, step: usize, cx: &mut Context<Self>) {
        let step = step.min(EXPLORE);
        if step > self.step && self.step < EXPLORE && !self.progress.seen.contains(&self.step) {
            self.progress.seen.push(self.step);
        }
        self.step = step;
        self.progress.step = step;
        if step == EXPLORE {
            self.progress.done = true;
        }
        write_progress(&self.progress);
        if step == DEMO_STEP {
            self.play_demo(cx);
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.step == FOLDERS_STEP {
            self.set_up_folders(cx);
        }
        if self.step == DEMO_STEP {
            (0..STEPS.len()).for_each(|i| {
                if !self.progress.seen.contains(&i) {
                    self.progress.seen.push(i);
                }
            });
        }
        self.go(self.step + 1, cx);
    }

    fn skip(&mut self, cx: &mut Context<Self>) {
        self.go(EXPLORE, cx);
    }

    fn picked_folders(&self) -> usize {
        self.folders.as_ref().map_or(0, |all| all.iter().filter(|f| f.picked && !f.ready).count())
    }

    /// `mini-ork init` in each picked folder, then add it to the project list.
    fn set_up_folders(&mut self, cx: &mut Context<Self>) {
        let picked: Vec<PathBuf> = self
            .folders
            .iter()
            .flatten()
            .filter(|f| f.picked && !f.ready)
            .map(|f| f.path.clone())
            .collect();
        if picked.is_empty() {
            return;
        }
        self.folder_note = Some(format!("Setting up {}…", plural(picked.len(), "folder")));
        let bin = board::mini_ork_bin();
        let task = cx.spawn(async move |this, cx| {
            let mut failed = Vec::new();
            for root in &picked {
                let home = root.join(".mini-ork");
                let outcome = cx
                    .background_spawn(board::run_action(bin.clone(), home.clone(), vec!["init".into()], false))
                    .await;
                match outcome {
                    Ok(_) => projects::remember_home(&home),
                    Err(error) => failed.push(format!("{}: {error}", short_path(root))),
                }
            }
            this.update(cx, |this, cx| {
                for folder in this.folders.iter_mut().flatten() {
                    if picked.contains(&folder.path) && folder.path.join(".mini-ork").is_dir() {
                        folder.ready = true;
                        folder.picked = false;
                    }
                }
                let done = picked.len() - failed.len();
                this.folder_note = Some(if failed.is_empty() {
                    format!("Set up {}. They are in your project list.", plural(done, "folder"))
                } else {
                    format!("Set up {}. Could not set up {}.", plural(done, "folder"), failed.join("; "))
                });
                cx.notify();
            })
            .ok();
        });
        self._probes.push(task);
    }

    fn set_budget(&mut self, budget: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.budget = Some(budget);
        let args: Vec<String> = match budget {
            Some(limit) => vec!["features".into(), "set-env".into(), BUDGET_ENV.into(), limit.to_string()],
            None => vec!["features".into(), "unset-env".into(), BUDGET_ENV.into()],
        };
        self.perform(json!({ "cli": args, "home": false }), window, cx);
        cx.notify();
    }

    /// Write the picked colour mode into Zed's own theme setting — the one key,
    /// nothing else. A fixed theme becomes One Light / One Dark by mode.
    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = Some(mode);
        let fs = <dyn fs::Fs>::global(cx);
        update_settings_file(fs, cx, move |content, _cx| {
            let appearance = match mode {
                Mode::System => settings::ThemeAppearanceMode::System,
                Mode::Dark => settings::ThemeAppearanceMode::Dark,
                Mode::Light => settings::ThemeAppearanceMode::Light,
            };
            let (light, dark) = match content.theme.theme.take() {
                Some(settings::ThemeSelection::Dynamic { light, dark, .. }) => (light, dark),
                _ => (settings::ThemeName("One Light".into()), settings::ThemeName("One Dark".into())),
            };
            content.theme.theme = Some(settings::ThemeSelection::Dynamic { mode: appearance, light, dark });
        });
        cx.notify();
    }

    fn connect_tracker(&mut self, id: &'static str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.trackers.contains(&id) {
            self.trackers.push(id);
        }
        self.terminal_note = Some(format!(
            "A terminal is running `mini-ork pm add {id}`. Paste your {name} API token there; it never appears on screen. \
             Then test the source from the Board's Sources tab."
        ));
        self.perform(json!({ "terminal": { "cli": ["pm", "add", id] } }), window, cx);
        cx.notify();
    }

    fn play_demo(&mut self, cx: &mut Context<Self>) {
        self.demo_done = 0;
        self.demo_finished = false;
        self._demo = cx.spawn(async move |this, cx| {
            for stage in 1..=DEMO.len() {
                cx.background_executor().timer(DEMO_TICK).await;
                let alive = this.update(cx, |this, cx| {
                    this.demo_done = stage;
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(DEMO_TICK / 2).await;
            this.update(cx, |this, cx| {
                this.demo_finished = true;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Today's daily cap from the board header, when a board has been read.
    fn current_cap(&self, cx: &App) -> Option<f64> {
        let workspace = self.workspace.upgrade()?;
        let store = BoardStore::for_workspace(&workspace, cx)?;
        store.read(cx).board.as_ref().map(|board| board.header.cap_usd)
    }
}

impl EventEmitter<()> for Welcome {}

impl Focusable for Welcome {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for Welcome {
    type Event = ();

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "Welcome to mini-ork".into()
    }

    fn tab_content(&self, params: TabContentParams, _window: &Window, _cx: &App) -> AnyElement {
        h_flex()
            .gap_1p5()
            .child(Icon::new(IconName::Book).size(IconSize::Small).color(if params.selected {
                Color::Accent
            } else {
                Color::Muted
            }))
            .child(Label::new("Welcome to mini-ork").single_line().color(params.text_color()))
            .into_any_element()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some("Welcome tour · reopen it any time with “mini-ork: welcome tour”".into())
    }
}

// ── drawing ────────────────────────────────────────────────────────────────

/// Every area of mini-ork, grouped, with the page that holds it.
const AREAS: [(&str, IconName, &str, &str, &str, Option<&str>); 15] = [
    ("Your work", IconName::Chat, "Threads and runs", "Start work in a thread. Every run, live or finished, with its steps, changes and cost.", "runs", None),
    ("Your work", IconName::Bell, "Inbox", "What is waiting on you: reviews, approvals and questions from running work.", "inbox", None),
    ("Your work", IconName::ListTodo, "Board", "Tickets from Linear, Jira and GitHub, and the runs working on them.", "kanban", None),
    ("Your work", IconName::GitBranch, "Changes", "Each run's worktree, and the review before anything is pushed.", "changes", None),
    ("Proof", IconName::CheckDouble, "Verify and certify", "Verdicts, gates, human approvals, and certificates for any fix.", "verify", None),
    ("Proof", IconName::Sparkle, "Learning and memory", "Lessons from past runs, the rules you approved, and what the next run will read.", "learn", None),
    ("Proof", IconName::DatabaseZap, "Context", "ContextNest memory shared by your agent sessions.", "context", None),
    ("Build and automate", IconName::ListTree, "Recipes and epics", "The workflows runs follow, specs, and epics built from a roadmap.", "recipes", None),
    ("Build and automate", IconName::Rerun, "Automations", "Scheduled runs, and the scheduler that works through your epics.", "autos", None),
    ("Build and automate", IconName::Blocks, "Skills and plugins", "Skills, plugin packs and MCP tools your runs can use.", "skills", None),
    ("Run it your way", IconName::UserGroup, "Agents and cost", "Which model does each role, how work is routed, and spend against your limit.", "lanes", None),
    ("Run it your way", IconName::Server, "Nodes and sandboxes", "Run work on other machines or in cloud sandboxes.", "nodes", None),
    ("Run it your way", IconName::Settings, "Setup and health", "Readiness checks, your projects, Zed wiring and exports.", "setup", None),
    ("Run it your way", IconName::Link, "Connect other tools", "An A2A endpoint, scoped API keys, team roles, the Python SDK and the Node client.", "features", None),
    ("Run it your way", IconName::Book, "All features", "The full catalogue, with what each feature needs to switch on.", "features", None),
];

fn lede(title: &str, sub: &str) -> AnyElement {
    v_flex()
        .w_full()
        .items_center()
        .gap_1p5()
        .child(p::text(title.to_string(), 22., p::TEXT).font_weight(FontWeight::MEDIUM))
        .child(p::text(sub.to_string(), 13.5, p::MUTED).max_w(rems_from_px(540_f32)).text_center())
        .into_any_element()
}

fn group(title: &str, hint: Option<&str>, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2p5()
        .child(
            v_flex()
                .gap_0p5()
                .child(p::text(title.to_string(), 14., p::TEXT).font_weight(FontWeight::SEMIBOLD))
                .when_some(hint, |d, hint| d.child(p::text(hint.to_string(), 12.5, p::MUTED))),
        )
        .child(body)
        .into_any_element()
}

/// Rows in one bordered box, a rule between each.
fn boxed(rows: Vec<AnyElement>) -> Div {
    let mut list = v_flex()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(c(p::BORDER))
        .bg(c(p::CHROME))
        .overflow_hidden();
    for (i, row) in rows.into_iter().enumerate() {
        list = list.child(div().w_full().when(i > 0, |d| d.border_t_1().border_color(c(p::BORDER))).child(row));
    }
    list
}

fn info_row(icon: IconName, title: &str, line: &str) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .px_3p5()
        .py_2p5()
        .child(div().pt_0p5().child(Icon::new(icon).size(IconSize::Small).color(Color::Muted)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(p::text(title.to_string(), 13., p::TEXT))
                .child(p::text(line.to_string(), 12.5, p::MUTED)),
        )
        .into_any_element()
}

fn pill(label: impl Into<SharedString>, colour: u32) -> AnyElement {
    div()
        .flex_none()
        .px_2()
        .rounded_full()
        .bg(c(colour).opacity(0.15))
        .text_color(c(colour))
        .text_size(rems_from_px(11.5_f32))
        .child(label.into())
        .into_any_element()
}

fn mono(text: impl Into<SharedString>, colour: u32, cx: &App) -> Div {
    div().font(p::mono_font(cx)).text_size(rems_from_px(12_f32)).text_color(c(colour)).child(text.into())
}

fn example(label: &str) -> AnyElement {
    h_flex()
        .w_full()
        .justify_center()
        .gap_2()
        .child(div().w(px(28.)).h_px().bg(c(p::BORDER2)))
        .child(p::text(label.to_string(), 11.5, p::SUB))
        .child(div().w(px(28.)).h_px().bg(c(p::BORDER2)))
        .into_any_element()
}

fn tick(text: impl Into<SharedString>) -> AnyElement {
    h_flex()
        .gap_1p5()
        .child(Icon::new(IconName::Check).size(IconSize::XSmall).color(Color::Success))
        .child(p::text(text.into(), 12., p::BODY))
        .into_any_element()
}

/// A Back / Next card: a small line naming the move, the step it leads to.
fn nav_card(id: &'static str, small: String, label: String, forward: bool, finish: bool) -> Stateful<Div> {
    let line = h_flex()
        .gap_1p5()
        .when(!forward, |d| d.child(Icon::new(IconName::ArrowLeft).size(IconSize::XSmall).color(Color::Muted)))
        .child(p::text(label, 13., p::TEXT))
        .when(forward, |d| d.child(Icon::new(IconName::ArrowRight).size(IconSize::XSmall)));
    v_flex()
        .id(id)
        .min_w(px(170.))
        .px_3p5()
        .py_2()
        .gap_0p5()
        .rounded(px(8.))
        .border_1()
        .border_color(c(if finish { p::BLUE } else { p::BORDER2 }))
        .when(forward, |d| d.items_end())
        .bg(c(p::BG))
        .hover(|s| s.bg(c(p::HOVER)))
        .cursor_pointer()
        .child(p::text(small, 11.5, p::SUB))
        .child(line)
}

/// A colour mode drawn as the window it gives: One Dark, One Light, or both.
fn swatch(mode: Mode) -> AnyElement {
    let pane = |bg: u32, bar: u32, line: u32, accent: u32| {
        h_flex()
            .flex_1()
            .h_full()
            .bg(rgb(bg))
            .child(
                v_flex()
                    .w(px(22.))
                    .h_full()
                    .bg(rgb(bar))
                    .p_1()
                    .gap_1()
                    .child(div().h(px(3.)).rounded_sm().bg(rgb(accent)))
                    .child(div().h(px(3.)).rounded_sm().bg(rgb(line))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .p_1p5()
                    .gap_1()
                    .child(div().h(px(3.)).w_full().rounded_sm().bg(rgb(line)))
                    .child(div().h(px(3.)).w(px(30.)).rounded_sm().bg(rgb(line))),
            )
    };
    let dark = || pane(0x282c33, 0x2f343e, 0x4a505c, 0x74ade8);
    let light = || pane(0xfafafa, 0xececed, 0xd4d5d8, 0x4a66d4);
    let inner = match mode {
        Mode::System => h_flex().size_full().child(dark()).child(light()),
        Mode::Dark => h_flex().size_full().child(dark()),
        Mode::Light => h_flex().size_full().child(light()),
    };
    div()
        .h(px(64.))
        .w_full()
        .rounded(px(5.))
        .overflow_hidden()
        .border_1()
        .border_color(c(p::BORDER))
        .child(inner)
        .into_any_element()
}

impl Welcome {
    fn rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex().gap_px();
        for (i, step) in STEPS.iter().enumerate() {
            let current = self.step == i;
            let seen = self.progress.seen.contains(&i) && !current;
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("welcome-rail-{i}")))
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .when(current, |d| d.bg(c(p::SELECTED)))
                    .hover(|s| s.bg(c(p::HOVER)))
                    .cursor_pointer()
                    .child(Icon::new(if seen { IconName::Check } else { step.icon }).size(IconSize::Small).color(
                        if current {
                            Color::Accent
                        } else if seen {
                            Color::Success
                        } else {
                            Color::Muted
                        },
                    ))
                    .child(p::text(format!("{}. {}", i + 1, step.title), 12.5, if current { p::TEXT } else { p::BODY }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(i, cx))),
            );
        }
        let explore = self.step == EXPLORE;
        v_flex()
            .w(px(228.))
            .flex_none()
            .h_full()
            .bg(c(p::CHROME))
            .border_r_1()
            .border_color(c(p::BORDER))
            .px_2()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .px_2()
                    .pb_2()
                    .gap_2()
                    .child(Icon::new(IconName::Book).size(IconSize::Small).color(Color::Accent))
                    .child(p::text("Welcome to mini-ork", 13., p::TEXT).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(list)
            .child(div().mx_2().my_2().h_px().bg(c(p::BORDER)))
            .child(
                h_flex()
                    .id("welcome-rail-explore")
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .when(explore, |d| d.bg(c(p::SELECTED)))
                    .hover(|s| s.bg(c(p::HOVER)))
                    .cursor_pointer()
                    .child(Icon::new(IconName::Blocks).size(IconSize::Small).color(if explore {
                        Color::Accent
                    } else {
                        Color::Muted
                    }))
                    .child(p::text("Everything mini-ork does", 12.5, if explore { p::TEXT } else { p::BODY }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go(EXPLORE, cx))),
            )
            .into_any_element()
    }

    fn crumbs(&self, cx: &mut Context<Self>) -> AnyElement {
        let (icon, here) = match STEPS.get(self.step) {
            Some(step) => (step.icon, format!("{}. {}", self.step + 1, step.title)),
            None => (IconName::Blocks, "Everything mini-ork does".to_string()),
        };
        h_flex()
            .w_full()
            .h(px(40.))
            .flex_none()
            .px_4()
            .gap_2()
            .child(p::text("Welcome to mini-ork", 12.5, p::SUB))
            .child(Icon::new(IconName::ChevronRight).size(IconSize::XSmall).color(Color::Muted))
            .child(Icon::new(icon).size(IconSize::Small).color(Color::Accent))
            .child(p::text(here, 12.5, p::TEXT))
            .child(div().flex_1())
            .when(self.step < EXPLORE, |d| {
                d.child(
                    Button::new("welcome-skip", "Skip tour")
                        .style(ButtonStyle::Transparent)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.skip(cx))),
                )
            })
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.step >= EXPLORE {
            return div().into_any_element();
        }
        let back: AnyElement = if self.step > 0 {
            nav_card("welcome-back", "Back".into(), STEPS[self.step - 1].title.into(), false, false)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let step = this.step - 1;
                    this.go(step, cx)
                }))
                .into_any_element()
        } else {
            div().min_w(px(170.)).into_any_element()
        };
        let (small, label) = match self.step {
            DEMO_STEP => ("Finish".to_string(), "Get started".to_string()),
            FOLDERS_STEP if self.picked_folders() > 0 => {
                (format!("Set up {}", plural(self.picked_folders(), "folder")), STEPS[self.step + 1].title.into())
            }
            step => ("Next".to_string(), STEPS[step + 1].title.into()),
        };
        h_flex()
            .w_full()
            .flex_none()
            .px_4()
            .pt_2()
            .pb_4()
            .gap_3()
            .child(back)
            .child(div().flex_1())
            .child(p::text(format!("{} of {}", self.step + 1, STEPS.len()), 12., p::SUB))
            .child(div().flex_1())
            .child(
                nav_card("welcome-next", small, label, true, self.step == DEMO_STEP)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.next(cx))),
            )
            .into_any_element()
    }

    fn page_button(&self, id: &'static str, label: &'static str, page: &'static str, tab: Option<&'static str>, cx: &mut Context<Self>) -> AnyElement {
        Button::new(id, label)
            .style(ButtonStyle::Outlined)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let action = match tab {
                    Some(tab) => json!({ "page": page, "tab": tab }),
                    None => json!({ "page": page }),
                };
                this.perform(action, window, cx)
            }))
            .into_any_element()
    }
}

// ── the steps ──────────────────────────────────────────────────────────────

impl Welcome {
    fn agents_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let adds = boxed(vec![
            info_row(IconName::UserGroup, "Any agent, step by step", "Claude Code, Codex, OpenCode or Gemini CLI. One run can plan with one model and review with another."),
            info_row(IconName::CheckDouble, "Checked before you see it", "Your tests are replayed on the change and a reviewer reads it. Every run ends with a verdict."),
            info_row(IconName::GitBranch, "Its own worktree", "Each run works in a separate git worktree, so your checkout is never touched."),
            info_row(IconName::Sparkle, "Better with every run", "When a run fails, the cause becomes a lesson that the next run reads first."),
        ]);
        // With a role map to read, an installed agent that a lane drives is a
        // choice; without one (an older engine), the rows only report.
        let can_pick = self.roles.is_some();
        let implementer = self.roles.as_ref().and_then(|roles| roles.get("implementer").cloned());
        let current = implementer.as_deref().and_then(agent_of);
        let mut rows: Vec<AnyElement> = AGENTS
            .iter()
            .enumerate()
            .map(|(i, (name, lane, bin, use_lane))| {
                let installed = self.agents.as_ref().map(|all| all[i].as_ref());
                let status: AnyElement = match installed {
                    None => p::text("Checking…", 12.5, p::SUB).into_any_element(),
                    Some(Some(path)) => h_flex()
                        .gap_1()
                        .child(Icon::new(IconName::Check).size(IconSize::XSmall).color(Color::Success))
                        .child(p::text(
                            if use_lane.is_some() {
                                format!("Installed · {}", short_path(path))
                            } else {
                                "Installed · no mini-ork lane drives it yet".to_string()
                            },
                            12.5,
                            p::MUTED,
                        ))
                        .into_any_element(),
                    Some(None) => p::text(format!("Not found: no `{bin}` on your PATH"), 12.5, p::SUB).into_any_element(),
                };
                let on = current == Some(i);
                let pickable = can_pick && use_lane.is_some() && matches!(installed, Some(Some(_)));
                let radio = div()
                    .size(px(16.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(c(if on { p::BLUE } else { p::BORDER2 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!pickable && !on, |d| d.opacity(0.4))
                    .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(c(p::BLUE))));
                let row = h_flex()
                    .id(SharedString::from(format!("welcome-agent-{i}")))
                    .w_full()
                    .gap_3()
                    .px_3p5()
                    .py_2p5()
                    .child(p::lane_mark(lane, 18.))
                    .child(v_flex().flex_1().min_w_0().child(p::text(name.to_string(), 13., p::TEXT)).child(status))
                    .when(can_pick, |d| d.child(radio));
                match (*use_lane, pickable && !on) {
                    (Some(target), true) => row
                        .hover(|s| s.bg(c(p::HOVER)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.use_agent(target, window, cx)))
                        .into_any_element(),
                    _ => row.into_any_element(),
                }
            })
            .collect();
        let note = match (&self.roles, &implementer) {
            (None, _) => "Checked on this computer. Nothing was sent to a model.".to_string(),
            (Some(_), Some(lane)) => match current {
                Some(i) => format!("{} writes the code in new runs (lane {lane}). Saved for you only.", AGENTS[i].0),
                None => format!("New runs write code with the {lane} lane. Pick an agent to change that."),
            },
            (Some(_), None) => "Pick the agent that writes the code in new runs.".to_string(),
        };
        rows.push(
            h_flex()
                .w_full()
                .gap_2()
                .px_3p5()
                .py_2()
                .child(
                    Button::new("welcome-recheck", "Check again")
                        .style(ButtonStyle::Outlined)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.check_agents(cx);
                            this.read_roles(Duration::ZERO, cx);
                        })),
                )
                .child(self.page_button(
                    "welcome-routing",
                    if can_pick { "Every role and lane" } else { "Choose which agent does what" },
                    "lanes",
                    Some("routing"),
                    cx,
                ))
                .child(div().flex_1())
                .child(p::text(note, 12., p::SUB))
                .into_any_element(),
        );
        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Your coding agents, working as one team",
                "mini-ork plans each task, hands every step to the agent that suits it, and checks the work before it reaches you.",
            ))
            .child(group("What mini-ork adds", None, adds))
            .child(group(
                "Agents on this computer",
                Some(if can_pick {
                    "Pick the one that writes the code in new runs. Review panels mix model families, and mini-ork warns when they collapse into one."
                } else {
                    "Each step of a run goes to the agent its role is mapped to. Review panels mix model families, and mini-ork warns when they collapse into one."
                }),
                boxed(rows),
            ))
            .into_any_element()
    }

    fn personalize_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme_now = cx.theme().name.clone();
        let modes = [
            (Mode::System, "System", "Follows your Mac"),
            (Mode::Dark, "Dark", "One Dark"),
            (Mode::Light, "Light", "One Light"),
        ];
        let mut cards = h_flex().w_full().gap_3();
        for (i, (mode, title, sub)) in modes.into_iter().enumerate() {
            let on = self.mode == Some(mode);
            cards = cards.child(
                v_flex()
                    .id(SharedString::from(format!("welcome-mode-{i}")))
                    .flex_1()
                    .min_w_0()
                    .p_2p5()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c(if on { p::BLUE } else { p::BORDER }))
                    .bg(c(p::CHROME))
                    .hover(|s| s.border_color(c(p::BORDER2)))
                    .cursor_pointer()
                    .child(swatch(mode))
                    .child(v_flex().child(p::text(title, 13., p::TEXT)).child(p::text(sub, 12., p::MUTED)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_mode(mode, cx))),
            );
        }

        let cap = self.current_cap(cx);
        let chosen = self
            .budget
            .or_else(|| cap.and_then(|cap| BUDGETS.into_iter().find(|b| b.map(f64::from) == Some(cap))));
        let mut seg = h_flex().rounded(px(6.)).border_1().border_color(c(p::BORDER2)).overflow_hidden();
        for (i, budget) in BUDGETS.into_iter().enumerate() {
            let on = chosen == Some(budget);
            let label = budget.map_or("No limit".to_string(), |n| format!("${n}"));
            seg = seg.child(
                div()
                    .id(SharedString::from(format!("welcome-budget-{i}")))
                    .px_3p5()
                    .py_1()
                    .when(i > 0, |d| d.border_l_1().border_color(c(p::BORDER2)))
                    .when(on, |d| d.bg(c(p::BLUE).opacity(0.15)))
                    .hover(|s| s.bg(c(p::HOVER)))
                    .cursor_pointer()
                    .child(p::text(label, 12.5, if on { p::BLUE } else { p::MUTED }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.set_budget(budget, window, cx))),
            );
        }
        let hint = match (self.budget, cap) {
            (Some(Some(n)), _) => format!("Runs pause when today's spend reaches ${n}. You can resume a paused run."),
            (Some(None), _) => "Runs never pause for spend. The title bar still shows what today has cost.".to_string(),
            (None, Some(cap)) => format!("Today's limit is ${cap:.0}. Runs pause when spend reaches it."),
            (None, None) => "Runs pause when today's spend reaches the limit.".to_string(),
        };

        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Make the IDE yours",
                "Pick how it looks and how much mini-ork may spend in a day. Both change only when you click.",
            ))
            .child(group("Color mode", Some(&format!("Now: {theme_now}. Picking one writes Zed's theme setting.")), cards))
            .child(group(
                "Daily spend limit",
                None,
                h_flex()
                    .w_full()
                    .gap_3()
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c(p::BORDER))
                    .bg(c(p::CHROME))
                    .child(seg)
                    .child(p::text(hint, 12.5, p::MUTED).flex_1()),
            ))
            .child(
                p::text("Saved to this project with `mini-ork features set-env MO_DAILY_BUDGET_USD`. Change it later in Agents and cost.", 12., p::SUB),
            )
            .into_any_element()
    }

    fn tickets_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let column = |n: &str, label: &str, body: Div| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(p::text(format!("{n}  {}", label.to_uppercase()), 11., p::SUB))
                .child(body.w_full().h(px(196.)).p_3().gap_2().rounded(px(8.)).border_1().border_color(c(p::BORDER)).bg(c(p::CHROME)))
        };
        let ticket = v_flex()
            .child(h_flex().gap_2().child(mono("LIN-482", p::SUB, cx)).child(div().flex_1()).child(pill("In review", p::BLUE)))
            .child(p::text("Retry failed webhook deliveries with backoff", 13.5, p::TEXT))
            .child(div().flex_1())
            .child(h_flex().gap_1p5().child(Icon::new(IconName::Split).size(IconSize::XSmall).color(Color::Muted)).child(p::text("Handed to mini-ork", 12., p::SUB)));
        let run = v_flex()
            .child(h_flex().gap_2().child(mono("code-fix", p::SUB, cx)).child(div().flex_1()).child(pill("Proven", p::GREEN)))
            .child(mono("lin-482-webhook-retry", p::MUTED, cx))
            .child(tick("Planned 3 changes"))
            .child(tick("Edited 4 files · +112 −9"))
            .child(tick("Tests replayed: 38 passed"))
            .child(tick("Reviewed by a second model"))
            .child(div().flex_1())
            .child(mono("$0.42 · 6m 12s", p::SUB, cx));
        let pull = v_flex()
            .child(
                h_flex()
                    .gap_1p5()
                    .child(Icon::new(IconName::PullRequest).size(IconSize::Small).color(Color::Success))
                    .child(mono("#214", p::BLUE, cx))
                    .child(p::text("Open", 12., p::MUTED)),
            )
            .child(p::text("fix(webhooks): retry failed deliveries with backoff", 13.5, p::TEXT))
            .child(div().flex_1())
            .child(pill("Linked to LIN-482", p::BLUE));
        let arrow = || div().pt(px(80.)).child(Icon::new(IconName::ArrowRight).size(IconSize::Small).color(Color::Muted));
        let flow = h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .child(column("1", "Ticket", ticket))
            .child(arrow())
            .child(column("2", "Run", run))
            .child(arrow())
            .child(column("3", "Pull request", pull));

        let tracker = |id: &'static str, name: &'static str, cx: &mut Context<Self>| {
            let opened = self.trackers.contains(&id);
            h_flex()
                .w_full()
                .gap_3()
                .px_3p5()
                .py_2()
                .child(Icon::new(IconName::ListTodo).size(IconSize::Small).color(Color::Muted))
                .child(p::text(name, 13., p::TEXT).flex_1())
                .child(
                    Button::new(SharedString::from(format!("welcome-connect-{id}")), if opened { "Opened in a terminal" } else { "Connect" })
                        .style(ButtonStyle::Outlined)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.connect_tracker(id, name, window, cx))),
                )
                .into_any_element()
        };
        let mut rows = vec![
            tracker("linear", "Linear", cx),
            tracker("jira", "Jira", cx),
            h_flex()
                .w_full()
                .gap_3()
                .px_3p5()
                .py_2p5()
                .child(Icon::new(IconName::Github).size(IconSize::Small).color(Color::Muted))
                .child(p::text("GitHub Issues", 13., p::TEXT).flex_1())
                .child(p::text("Comes with GitHub, the next step", 12., p::SUB))
                .into_any_element(),
        ];
        if let Some(note) = &self.terminal_note {
            rows.push(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .px_3p5()
                    .py_2p5()
                    .bg(c(p::BG))
                    .child(Icon::new(IconName::Terminal).size(IconSize::Small).color(Color::Muted))
                    .child(p::text(note.clone(), 12., p::MUTED).flex_1())
                    .into_any_element(),
            );
        }

        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Hand your tickets to mini-ork",
                "Pick a ticket. mini-ork plans it, builds it in its own worktree, checks it, and opens the pull request.",
            ))
            .child(v_flex().w_full().gap_3().child(example("Example run")).child(flow))
            .child(group("Connect a tracker so mini-ork can pick up your tickets", None, boxed(rows)))
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::Lock).size(IconSize::XSmall).color(Color::Muted))
                    .child(p::text("Tokens go to the mini-ork vault, never into a config file.", 12.5, p::MUTED))
                    .child(div().flex_1())
                    .child(self.page_button("welcome-sources", "Your ticket sources", "kanban", Some("sources"), cx)),
            )
            .into_any_element()
    }

    fn github_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |title: &str, meta: AnyElement, selected: bool, icon: IconName, colour: Color| {
            h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .px_2()
                .py_1p5()
                .rounded(px(6.))
                .when(selected, |d| d.bg(c(p::SELECTED)))
                .child(div().pt_0p5().child(Icon::new(icon).size(IconSize::XSmall).color(colour)))
                .child(v_flex().flex_1().min_w_0().gap_0p5().child(p::text(title.to_string(), 12.5, p::TEXT).truncate()).child(meta))
        };
        let meta = |parts: Vec<AnyElement>| h_flex().gap_2().flex_wrap().children(parts).into_any_element();
        let heading = |label: &str, count: usize| {
            h_flex()
                .gap_1p5()
                .px_2()
                .pt_2()
                .child(p::text(label.to_string(), 12., p::BODY))
                .child(p::text(count.to_string(), 12., p::SUB))
        };
        let list = v_flex()
            .flex_1()
            .min_w_0()
            .p_1p5()
            .child(heading("Needs you", 2))
            .child(row(
                "fix(webhooks): retry failed deliveries with backoff",
                meta(vec![mono("#214", p::SUB, cx).into_any_element(), pill("Proven", p::GREEN), p::text("Review requested", 11.5, p::SUB).into_any_element()]),
                true,
                IconName::PullRequest,
                Color::Success,
            ))
            .child(row(
                "feat(api): paginate the invoices endpoint",
                meta(vec![mono("#211", p::SUB, cx).into_any_element(), pill("Unverified", p::YELLOW), p::text("No test reaches the new code", 11.5, p::SUB).into_any_element()]),
                false,
                IconName::PullRequest,
                Color::Success,
            ))
            .child(heading("Running", 1))
            .child(row(
                "chore: bump pydantic to 2.9",
                meta(vec![p::text("Checking · stage 3 of 5", 11.5, p::SUB).into_any_element(), mono("$0.18", p::SUB, cx).into_any_element()]),
                false,
                IconName::Circle,
                Color::Accent,
            ))
            .child(heading("Ready to merge", 3));
        let kv = |k: &str, v: AnyElement| {
            h_flex().gap_3().child(p::text(k.to_string(), 12., p::SUB).w(px(84.))).child(div().flex_1().min_w_0().child(v))
        };
        let detail = v_flex()
            .w(px(250.))
            .flex_none()
            .p_3()
            .gap_2()
            .border_l_1()
            .border_color(c(p::BORDER))
            .bg(c(p::BG))
            .child(p::text("fix(webhooks): retry failed deliveries with backoff", 13., p::TEXT))
            .child(kv("Verdict", pill("Proven", p::GREEN)))
            .child(kv("Tests", p::text("38 passed, replayed on the change", 12., p::BODY).into_any_element()))
            .child(kv("Reviewed by", p::text("Claude Code, another family", 12., p::BODY).into_any_element()))
            .child(kv("Spend", mono("$0.42", p::BODY, cx).into_any_element()))
            .child(h_flex().pt_1().gap_2().child(pill("Merge", p::BLUE)).child(pill("Request changes", p::MUTED)));
        let board = h_flex()
            .w_full()
            .items_start()
            .rounded(px(8.))
            .border_1()
            .border_color(c(p::BORDER))
            .bg(c(p::CHROME))
            .overflow_hidden()
            .child(list)
            .child(detail);

        let (line, state): (String, AnyElement) = match &self.github {
            GitHub::Checking => ("Looking for a GitHub sign-in on this computer…".into(), div().into_any_element()),
            GitHub::SignedIn(account) => (
                "Found a sign-in from the GitHub CLI on this computer.".into(),
                pill(format!("Connected as {account}"), p::GREEN),
            ),
            GitHub::SignedOut => (
                "Sign in with `gh auth login` in the terminal that opens, then check again.".into(),
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("welcome-gh-login", "Open a terminal")
                            .style(ButtonStyle::Outlined)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.perform(json!({ "terminal": {} }), window, cx))),
                    )
                    .child(
                        Button::new("welcome-gh-check", "Check again")
                            .style(ButtonStyle::Transparent)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_github(cx))),
                    )
                    .into_any_element(),
            ),
            GitHub::NoCli => (
                "Install the GitHub CLI (`brew install gh`), sign in with `gh auth login`, then check again.".into(),
                Button::new("welcome-gh-check", "Check again")
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_github(cx)))
                    .into_any_element(),
            ),
        };
        let connect = h_flex()
            .w_full()
            .gap_3()
            .p_3p5()
            .rounded(px(8.))
            .border_1()
            .border_color(c(p::BORDER))
            .bg(c(p::CHROME))
            .child(Icon::new(IconName::Github).size(IconSize::Medium))
            .child(v_flex().flex_1().min_w_0().child(p::text("Connect GitHub", 14., p::TEXT)).child(p::text(line, 12.5, p::MUTED)))
            .child(state);

        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Every run, with what's waiting on you",
                "Your runs and their pull requests on one board: what needs your review, what is still running, and what is ready to merge.",
            ))
            .child(v_flex().w_full().gap_3().child(example("Example board")).child(board))
            .child(connect)
            .into_any_element()
    }

    fn folders_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        let all = self.folders.as_deref().unwrap_or_default();
        let free = all.iter().filter(|f| !f.ready).count();
        rows.push(
            h_flex()
                .w_full()
                .px_3p5()
                .py_2()
                .child(p::text("Recent project folders", 13., p::TEXT).font_weight(FontWeight::MEDIUM).flex_1())
                .when(free > 0, |d| {
                    d.child(
                        Button::new("welcome-folders-all", if self.picked_folders() < free { "Select all" } else { "Clear" })
                            .style(ButtonStyle::Transparent)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let pick = this.picked_folders() < free;
                                for folder in this.folders.iter_mut().flatten().filter(|f| !f.ready) {
                                    folder.picked = pick;
                                }
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        );
        match &self.folders {
            None => rows.push(p::text("Looking through your Claude Code and Codex history…", 12.5, p::SUB).px_3p5().py_3().into_any_element()),
            Some(found) if found.is_empty() => rows.push(
                p::text("No recent project folders in your agent history. You can add one later from Setup → Projects.", 12.5, p::SUB)
                    .px_3p5()
                    .py_3()
                    .into_any_element(),
            ),
            Some(found) => {
                for (i, folder) in found.iter().enumerate() {
                    let on = folder.picked || folder.ready;
                    let check = div()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(c(if on { p::BLUE } else { p::BORDER2 }))
                        .when(on, |d| d.bg(c(p::BLUE)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |d| d.child(Icon::new(IconName::Check).size(IconSize::XSmall).color(Color::Custom(c(p::BG)))));
                    rows.push(
                        h_flex()
                            .id(SharedString::from(format!("welcome-folder-{i}")))
                            .w_full()
                            .gap_3()
                            .px_3p5()
                            .py_2()
                            .when(!folder.ready, |d| d.hover(|s| s.bg(c(p::HOVER))).cursor_pointer())
                            .child(check)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(mono(short_path(&folder.path), p::TEXT, cx).truncate())
                                    .child(p::text(folder.sources.join(" · "), 11.5, p::SUB)),
                            )
                            .when(folder.ready, |d| d.child(pill("Already set up", p::GREEN)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(folder) = this.folders.as_mut().and_then(|all| all.get_mut(i)) {
                                    if !folder.ready {
                                        folder.picked = !folder.picked;
                                        cx.notify();
                                    }
                                }
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        let status = self.folder_note.clone().unwrap_or_else(|| match self.picked_folders() {
            0 => "Pick the folders mini-ork may work in.".to_string(),
            n => format!("{} selected", plural(n, "new folder")),
        });
        rows.push(
            h_flex()
                .w_full()
                .px_3p5()
                .py_2()
                .child(p::text(format!("Found {} in your agent history.", plural(all.len(), "folder")), 12., p::SUB).flex_1())
                .child(p::text(status, 12., p::MUTED))
                .into_any_element(),
        );
        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Which folders do you work in?",
                "These come from your recent Claude Code and Codex history. mini-ork adds a small .mini-ork folder to each one you pick and leaves your code alone.",
            ))
            .child(boxed(rows))
            .into_any_element()
    }

    fn organize_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let node = |indent: f32, icon: IconName, colour: Color, label: &str, key: Option<&str>, note: Option<&str>| {
            h_flex()
                .w_full()
                .gap_2()
                .pl(px(indent))
                .py_0p5()
                .child(Icon::new(icon).size(IconSize::XSmall).color(colour))
                .child(p::text(label.to_string(), 12.5, p::BODY))
                .when_some(key, |d, key| d.child(mono(key.to_string(), p::SUB, cx).text_size(rems_from_px(11_f32))))
                .child(div().flex_1())
                .when_some(note, |d, note| d.child(p::text(note.to_string(), 11.5, p::SUB)))
        };
        let tree = v_flex()
            .w(px(440.))
            .max_w_full()
            .p_3()
            .gap_0p5()
            .rounded(px(8.))
            .border_1()
            .border_color(c(p::BORDER))
            .bg(c(p::CHROME))
            .child(
                h_flex()
                    .gap_2()
                    .pb_1p5()
                    .child(Icon::new(IconName::ListTree).size(IconSize::Small).color(Color::Accent))
                    .child(p::text("Webhook reliability", 13.5, p::TEXT).font_weight(FontWeight::MEDIUM)),
            )
            .child(node(4., IconName::Folder, Color::Muted, "Done", None, None))
            .child(node(26., IconName::Check, Color::Success, "Log every delivery attempt", Some("LIN-479"), Some("merged #209")))
            .child(node(4., IconName::Folder, Color::Muted, "In progress", None, None))
            .child(node(26., IconName::Circle, Color::Accent, "Retry failed deliveries", Some("LIN-482"), None))
            .child(node(48., IconName::Chat, Color::Muted, "Thread: retry with backoff", None, None))
            .child(node(48., IconName::PullRequest, Color::Success, "fix(webhooks): retry failed deliveries", None, Some("Proven")))
            .child(node(4., IconName::Folder, Color::Muted, "Waiting", None, None))
            .child(node(26., IconName::Circle, Color::Muted, "Alert when deliveries keep failing", Some("LIN-483"), Some("after LIN-482")))
            .child(h_flex().w_full().pt_1p5().child(div().flex_1()).child(p::text("An example epic", 11.5, p::SUB)));
        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Epics keep bigger work in order",
                "An epic is one goal split into tasks. mini-ork starts each task as soon as the tasks it depends on are done.",
            ))
            .child(h_flex().w_full().justify_center().child(tree))
            .child(group(
                "How epics work",
                None,
                boxed(vec![
                    info_row(IconName::Book, "One epic per goal", "A feature, a migration or a clean-up."),
                    info_row(IconName::Rerun, "Tasks wait their turn", "The scheduler starts a task when everything it depends on is done, and stays inside your daily spend limit."),
                    info_row(IconName::Terminal, "Start from a roadmap", "Write the plan as markdown and mini-ork turns it into tasks: mini-ork epics ingest ROADMAP.md"),
                ]),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(self.page_button("welcome-epics", "Open epics", "recipes", Some("epics"), cx))
                    .child(self.page_button("welcome-autos", "Open automations", "autos", None, cx)),
            )
            .into_any_element()
    }

    fn proof_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let verdict = |name: &str, colour: u32, line: &str| {
            h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .px_3p5()
                .py_2p5()
                .child(div().w(px(92.)).flex_none().child(pill(name.to_string(), colour)))
                .child(p::text(line.to_string(), 12.5, p::BODY).flex_1())
                .into_any_element()
        };
        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Every run ends with proof, and teaches the next one",
                "mini-ork does not take an agent's word that it is done. It checks the work, says what it found, and keeps what it learned.",
            ))
            .child(group(
                "What a verdict means",
                None,
                boxed(vec![
                    verdict("PROVEN", p::GREEN, "A test that fails without the change passes with it, and nothing else broke."),
                    verdict("REFUTED", p::RED, "The change does not do what it claims, or it breaks something else."),
                    verdict("UNVERIFIED", p::YELLOW, "Nothing could measure it, for example no test reaches the code. You decide."),
                ]),
            ))
            .child(group(
                "What checks the work",
                None,
                boxed(vec![
                    info_row(IconName::CheckDouble, "Your tests, replayed", "The tests run on the change in its worktree, and a new test must fail without the change."),
                    info_row(IconName::UserGroup, "Reviewers from several families", "Review panels mix vendors, and a gate stops the verdict when a panel collapses into one family."),
                    info_row(IconName::Bell, "Human gates", "Risky steps such as merging or migrating wait in your Inbox for approval."),
                    info_row(IconName::Lock, "Limits", "Spend, scope and time limits stop a run that is going nowhere."),
                    info_row(IconName::FileCode, "Certify any fix", "mini-ork certify judges a change from any agent or person. It exits 0 for PROVEN, 1 for REFUTED and 2 for UNVERIFIED, so CI can gate on it."),
                ]),
            ))
            .child(group(
                "What it remembers",
                None,
                boxed(vec![
                    info_row(IconName::Sparkle, "Lessons", "A failed run becomes a lesson. The next run of the same kind reads it before it starts."),
                    info_row(IconName::ListTodo, "Rules you approve", "Turn a lesson into a rule. Approved rules go into every matching prompt."),
                    info_row(IconName::DatabaseZap, "Shared memory", "With ContextNest running, every agent session on this Mac draws on the same memory."),
                ]),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(self.page_button("welcome-verify", "Open Verify and safety", "verify", None, cx))
                    .child(self.page_button("welcome-learn", "Open Learning and memory", "learn", None, cx)),
            )
            .into_any_element()
    }

    fn demo_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut stages = v_flex().w_full().rounded(px(8.)).border_1().border_color(c(p::BORDER)).bg(c(p::CHROME));
        for (i, (name, who, detail, took)) in DEMO.iter().enumerate() {
            let done = i < self.demo_done;
            let running = i == self.demo_done && !self.demo_finished;
            let (icon, colour) = if done {
                (IconName::Check, Color::Success)
            } else if running {
                (IconName::LoadCircle, Color::Accent)
            } else {
                (IconName::Circle, Color::Muted)
            };
            let text_colour = if done || running { p::BODY } else { p::DIM };
            stages = stages.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .when(i > 0, |d| d.border_t_1().border_color(c(p::BORDER)))
                    .child(div().pt_0p5().child(Icon::new(icon).size(IconSize::XSmall).color(colour)))
                    .child(p::text(name.to_string(), 12.5, if done || running { p::TEXT } else { p::DIM }).w(px(56.)).flex_none())
                    .child(p::text(format!("{who} · {detail}"), 12.5, text_colour).flex_1())
                    .when(done, |d| d.child(mono(took.to_string(), p::SUB, cx))),
            );
        }
        let finished = self.demo_finished;
        let verdict = v_flex()
            .w_full()
            .gap_1p5()
            .p_3p5()
            .rounded(px(8.))
            .border_1()
            .border_color(c(p::GREEN))
            .bg(c(p::GREEN).opacity(0.08))
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::CheckDouble).size(IconSize::Small).color(Color::Success))
                    .child(p::text("Proven", 15., p::GREEN).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(p::text(
                "The fix is real: the new test fails before the change and passes after it, and the reviewer found nothing to change.",
                13.,
                p::BODY,
            ))
            .child(mono("6m 12s · $0.42 · 2 model families", p::MUTED, cx));
        let bar = h_flex()
            .w_full()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(8.))
            .border_1()
            .border_color(c(p::BORDER))
            .bg(c(p::CHROME))
            .child(Icon::new(if finished { IconName::Info } else { IconName::PlayOutlined }).size(IconSize::Small).color(Color::Accent))
            .child(
                p::text(
                    if finished {
                        "The demo is paused so you can look around. Start your own thread when you are ready."
                    } else {
                        "The demo is running. Each stage appears as it finishes."
                    },
                    12.5,
                    p::MUTED,
                )
                .flex_1(),
            )
            .child(
                Button::new("welcome-replay", "Replay")
                    .style(ButtonStyle::Transparent)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.play_demo(cx))),
            )
            .child(
                Button::new("welcome-thread", "Start a thread")
                    .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.perform(json!({ "thread": "" }), window, cx))),
            );
        v_flex()
            .w_full()
            .gap_4()
            .child(p::text("Demo thread · replayed, not a real run", 12., p::SUB).w_full().text_center())
            .child(
                h_flex().w_full().child(div().flex_1()).child(
                    div()
                        .max_w(rems_from_px(460_f32))
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c(p::BORDER))
                        .bg(c(p::CHROME))
                        .child(p::text("Retry failed webhook deliveries with exponential backoff (LIN-482)", 13., p::TEXT)),
                ),
            )
            .child(p::text(
                "This is a code fix, so I'm running the code-fix recipe in a new worktree, lin-482-webhook-retry.",
                13.5,
                p::BODY,
            ))
            .child(
                h_flex()
                    .w_full()
                    .child(p::text("Stages", 12.5, p::SUB))
                    .child(div().flex_1())
                    .child(p::text(format!("{} of {} done", self.demo_done, DEMO.len()), 12.5, p::SUB)),
            )
            .child(stages)
            .when(finished, |d| {
                d.child(verdict)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(IconName::Sparkle).size(IconSize::XSmall).color(Color::Warning))
                            .child(p::text(
                                "Lesson saved: webhook tests need the fake clock. The next run in this project reads it first.",
                                12.5,
                                p::MUTED,
                            )),
                    )
                    .child(p::text("LIN-483 was waiting on this ticket. Want me to start it now?", 13.5, p::BODY))
            })
            .child(bar)
            .into_any_element()
    }

    fn explore_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut groups = v_flex().w_full().gap_6();
        let mut current: Option<&str> = None;
        let mut rows: Vec<AnyElement> = Vec::new();
        let flush = |groups: Div, title: Option<&str>, rows: &mut Vec<AnyElement>| match title {
            Some(title) if !rows.is_empty() => groups.child(group(title, None, boxed(std::mem::take(rows)))),
            _ => groups,
        };
        for (i, (heading, icon, title, line, page, tab)) in AREAS.iter().enumerate() {
            if current != Some(*heading) {
                groups = flush(groups, current, &mut rows);
                current = Some(*heading);
            }
            let (page, tab) = (*page, *tab);
            rows.push(
                h_flex()
                    .id(SharedString::from(format!("welcome-area-{i}")))
                    .w_full()
                    .items_start()
                    .gap_3()
                    .px_3p5()
                    .py_2p5()
                    .hover(|s| s.bg(c(p::HOVER)))
                    .cursor_pointer()
                    .child(div().pt_0p5().child(Icon::new(*icon).size(IconSize::Small).color(Color::Muted)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(p::text(title.to_string(), 13., p::TEXT))
                            .child(p::text(line.to_string(), 12.5, p::MUTED)),
                    )
                    .child(div().pt_0p5().child(Icon::new(IconName::ArrowRight).size(IconSize::XSmall).color(Color::Muted)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let action = match tab {
                            Some(tab) => json!({ "page": page, "tab": tab }),
                            None => json!({ "page": page }),
                        };
                        this.perform(action, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        groups = flush(groups, current, &mut rows);
        v_flex()
            .w_full()
            .gap_7()
            .child(lede(
                "Everything mini-ork does",
                "Each area has its own page. Open one now, or find it later in the activity bar or the command palette.",
            ))
            .child(
                h_flex()
                    .w_full()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("welcome-explore-thread", "Start a thread")
                            .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.perform(json!({ "thread": "" }), window, cx))),
                    )
                    .child(self.page_button("welcome-explore-board", "Open the board", "kanban", None, cx)),
            )
            .child(groups)
            .child(
                p::text("Reopen this tour any time: command palette, then “mini-ork: welcome tour”.", 12., p::SUB)
                    .w_full()
                    .text_center(),
            )
            .into_any_element()
    }
}

impl Render for Welcome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.step {
            0 => self.agents_step(cx),
            1 => self.personalize_step(cx),
            2 => self.tickets_step(cx),
            3 => self.github_step(cx),
            4 => self.folders_step(cx),
            5 => self.organize_step(cx),
            6 => self.proof_step(cx),
            7 => self.demo_step(cx),
            _ => self.explore_view(cx),
        };
        let wide = matches!(self.step, 2 | 3);
        h_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .items_start()
            .bg(c(p::BG))
            .child(self.rail(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.crumbs(cx))
                    .child(
                        div()
                            .id("welcome-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                h_flex().w_full().justify_center().px_6().pt_4().pb_8().child(
                                    v_flex()
                                        .w_full()
                                        .max_w(rems_from_px(if wide { 760_f32 } else { 620_f32 }))
                                        .child(body),
                                ),
                            ),
                    )
                    .child(self.footer(cx)),
            )
    }
}
