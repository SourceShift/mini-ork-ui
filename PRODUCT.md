# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

<!-- The shipped surface is a native desktop app: the mini-ork IDE, a GPUI crate
(`mini_ork_ui`) built inside a fork of the Zed editor (SourceShift/zed-mini-ork).
Its design language is Zed's desktop UI, not iOS or Android; design prototypes
are drawn as HTML first and then ported to GPUI. -->

## Users

Primary (confirmed 2026-12-07): engineers who already use a coding agent such as
Claude Code or Codex but have never run a mini-ork recipe. They open the IDE for
the first time on their own laptop, inside a real project, and want to hand a
real task to agents without losing track of what the agents are doing.

Secondary: existing mini-ork operators (the maintainer among them) who run many
recipes a day across several projects and watch runs, review gates, spend and
learnings from the IDE.

## Product Purpose

mini-ork is a task operating system for coding agents: it classifies a request,
plans it, executes it with heterogeneous models, verifies the result, reflects,
and improves its own prompts from what happened. The IDE is the place a person
starts runs, follows them, decides on what needs a human, and merges what was
proven.

Success for a new user: their first real task runs end to end in their own
project, ends with a verification verdict they understand, and they know where
to look next time.

## Positioning

Other agent shells run one agent and trust its claim that it is done. mini-ork
runs a recipe of steps across several model families, replays the tests on the
change before calling it fixed, draws review panels from several model families
(a gate stops a verdict when a panel collapses into one family; a single
reviewer may share the author's family, which `agents_config` warns about),
keeps every run in its own git worktree, caps spend per day, and turns failures
into lessons the next run reads. A run's outcome is a three-valued verdict
(PROVEN, REFUTED, UNVERIFIED, with ABSTAIN where nothing can be measured), never
a green tick by assertion.

## Operating Context

- Runs start from a thread message, a kickoff file, a tracker ticket, or an
  epic task picked by the scheduler. A run is `mini-ork run <recipe> <kickoff>`.
- Recipes (`code-fix`, `framework-edit`, `spec-driven-delivery`, audits, ...)
  define a DAG of nodes: planner, implementer, verifiers, reviewer, publisher.
- Lanes are agents and models: Claude Code (anthropic-native), Codex
  (codex-native), OpenCode (opencode-native), Gemini CLI, and gateway models.
- Trackers: Linear and Jira through `mini-ork pm add|test|remove`; tokens go to
  the vault, never into `config/pm.yaml`.
- GitHub through the `gh` CLI (publisher opens pull requests).
- Projects are folders with a `.mini-ork/` home created by `mini-ork init`; the
  IDE's project list lives in `~/.config/mini-ork/projects.json`.
- Epics group tasks with dependencies; the scheduler starts a task when its
  dependencies are done; `mini-ork epics ingest <roadmap.md>` creates them.
- The IDE reads mini-ork through its CLI and a local `mini-ork serve` on :7090;
  most pages are JSON from `mini-ork board page <key>`, drawn by one renderer.

## Capabilities and Constraints

- Every IDE colour follows the active Zed theme; the palette never hard-codes a
  second identity. Zed's UI font (`.ZedSans`, IBM Plex Sans) and buffer font
  (`.ZedMono`) are the type.
- The IDE never writes the user's Zed `settings.json` on its own; IDE defaults
  live in a default-settings overlay. A choice the user makes explicitly (for
  example a colour mode in the tour) may be written.
- Secrets never pass through argv, logs, page payloads or config files; a
  credential prompt needs a real terminal (`terminal` page action).
- Two delivery tiers for every feature: a secure, cloud-scalable tier and a
  simple laptop tier that works with no server and fails closed.
- The first-run tour opens on the first IDE launch with no saved tour progress
  and can be reopened from the command palette and Settings (confirmed
  2026-12-07). There is no mini-ork account sign-in in the IDE today.
- Known problem (user, 2026-12-07): the current shell is congested and hard to
  follow: three run lists on screen at once, every run expanded to 14-16 nodes,
  headers carrying a dozen chips.

## Evidence on Hand

- Reference journey: seven screenshots of Datadog Studio's welcome tour (set up
  agents, personalize, connect ticket tracker, connect GitHub, manage folders,
  organize your work, demo), supplied by the user as the model to follow.
- A screenshot of the current IDE showing the congestion (user, 2026-12-07).
- No customer quotes, benchmarks or published metrics exist for this surface;
  demo runs, tickets and pull requests in prototypes are synthetic and labelled.

## Product Principles

1. Show the outcome first. A run is its verdict, its change and its cost; the
   steps that produced it are one click away, never all on screen.
2. One place per kind of thing. One list of work, one detail view, one status
   line; no view repeats another one beside it.
3. Proof over claims. Surfaces show what was checked and by whom, and say
   plainly when something could not be measured.
4. Name things the way a developer does: tickets, pull requests, tests, spend;
   recipe and lane vocabulary appears only where it helps.
5. Nothing irreversible without a clear button: merges, spend and credentials
   are always an explicit action.
