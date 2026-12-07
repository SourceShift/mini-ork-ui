---
version: 1
slug: "design-welcome-tour-html"
primary_target: "design/welcome-tour.html"
related_targets: ["src/welcome.rs"]
---

---
version: 1
slug: "design-welcome-tour-html"
primary_target: "design/welcome-tour.html"
related_targets: []
---

# Welcome tour (first-run onboarding)

Scope: the first-run tour of the mini-ork IDE and the calmer shell it lives in. Mode: Operate (an app surface the visitor completes; onboarding playbook applies). Prototype in HTML first (`design/welcome-tour.html`), then port to GPUI in `src/`.

Audience and job: an engineer who already uses Claude Code or Codex, first IDE launch, own project open. Job: understand what mini-ork adds, make four choices (main agent, run view, colour mode, daily spend), connect tickets and GitHub if they want, pick project folders, and see one run reach a verdict.

Constraints: colours from the active Zed theme only; IBM Plex Sans (Zed UI font); never write Zed settings without an explicit choice; credentials only through a terminal action; every demo record labelled synthetic.

Native build (2026-12-08, `src/welcome.rs`): the shipped surface is a GPUI editor tab in mini_ork_ui, drawn to the HTML spec with these deliberate changes. The step list lives in a rail inside the tab, so the shared sidebar is untouched. "Run view" was dropped from Personalize because nothing in the IDE reads it yet (no inert controls). "Main agent" became "Agents on this computer" (detected on PATH) plus a link to Agents and cost, Routing, because no engine verb sets the implementer lane yet. A "Proof and memory" step was added before the demo, and an "Everything mini-ork does" view after it maps all 15 areas to their pages (user, 2026-12-08: expose every feature properly).

Wiring: colour mode writes Zed `theme.theme` (Dynamic mode); daily limit runs `mini-ork features set-env|unset-env MO_DAILY_BUDGET_USD`; trackers open a terminal running `mini-ork pm add <id>`; folders run `mini-ork init` per folder, then `projects::remember_home`; every "open" uses `store::perform` page actions. Progress lives in `~/.config/mini-ork/welcome.json` (`MINI_ORK_WELCOME_FILE`); auto-opens once when that file is missing; `MINI_ORK_WELCOME=0` disables it.

Unresolved: an engine verb to set the implementer agent in one click; whether the sidebar itself regroups every page under headings (the explore view does it for now).

## Direction contract

THESIS: The tour proves mini-ork's loop (ticket, plan, checked change, pull request) inside a calm shell, step by step; it refuses the category default of a modal carousel of feature cards and the current IDE's habit of showing every node at once.
OWN-WORLD: Zed's active theme, One Dark by default and One Light: blue-grey tinted neutrals, one blue accent for selection and primary actions, green, yellow and red reserved for verdicts and states. IBM Plex Sans at Zed's 12-14px desktop scale; mono only for paths, branches, ids and money. Hairline borders, 6px radii, flat surfaces, shadows only on floating popovers.
STORY: The visitor learns what mini-ork does, picks a main agent, sets how runs look, connects tickets and GitHub, picks folders, sees how epics organise work, watches one demo run reach PROVEN, then starts work.
FIRST VIEWPORT: Shell sidebar left (New thread, Runs, Inbox; Welcome project listing seven steps; Threads by day). Main pane: breadcrumb left, Skip tour right, one centred 600px column with title, one-line subtitle, "What mini-ork adds" list, "Main agent" radio list with detection status and Check again; Next card bottom right.
FORM: pinned whole by the user's Datadog Studio screenshots. seed: none (pinned) "an onboarding journey similar to this one". Signature interaction: picking a colour mode re-themes the whole prototype live; the step 7 demo streams a run stage by stage, then pauses.
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
