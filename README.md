<div align="center">

<img src="crates/alibi-app/assets/alibi.png" alt="" width="96">

# Alibi

**Your agents say it works. See the proof.**

A native Windows app that sits next to your coding agents, records what they really did, and
shows you which of their claims have evidence behind them.

<img src="docs/media/review.png" alt="Alibi's Review tab: finished work on the left, what the agent claims in the middle with a verdict for each claim, and what changed in the code on the right" width="960">

</div>

## What it does

An agent that finishes says "done, all tests pass". Alibi answers one question about that
sentence: **who saw it?**

| Verdict | What it means |
|---|---|
| **Proven** | Alibi saw the command run, or ran it again itself, and it passed |
| **Check failed** | It was checked, and it failed |
| **Out of date** | It passed, and then the code it covered changed |
| **No evidence** | Only the agent says so |

You accept the work, run its checks again, or send it back with the reasons already written. Go
through the change file by file and mark what you read. Click a line to say something about it, and
all your comments go back together. **Copy proof** puts the claims, their verdicts and what shows
them in the clipboard, ready for a pull request. **Commit** saves the files of that work in git,
with what was checked, and what was not, written in the message. Accepting or committing work that
failed, or that nothing proves, takes a second press.

<img src="docs/media/work.png" alt="Alibi's Work tab: on the left every session grouped by project with a coloured mark for how it stands, and on the right what needs you, then one line for each session with its step, its agents and how full its context is" width="960">

- **Where everything is.** Sessions are grouped by project, with the agents each one started
  inside it, and what waits for you first. Each one has a mark with its colour: amber needs you,
  blue is working, green is finished and proven, red failed. A session speaks for everyone under
  it. Pin, rename, archive or filter them, or press `N` to go
  to the next one that needs you.
- **Work you can see.** One line for each session: the step it is on, how many of its agents work or
  need you, and how full its context is. Open it to see every agent as a thread that grows while it
  works, coloured by what it was doing. When it ends you get its picture, what it says works and
  what is left for you.
- **The result, not the process.** Work ends with a few points: what works now, what is left for
  you, what was not checked. If a page changed, Alibi opens it in a hidden browser, uses it as the
  agent asked and films it. If there is a decision to make, you get the options with the one the
  agent recommends, and answer with a click.
- **Answer without the terminal.** When an agent asks for permission, or asks a question, Alibi
  shows it whole with its buttons: allow once, deny, or one of the options. The terminal asks at the
  same time, and the first answer counts. Only your click says yes.
- **Go back.** Alibi keeps a copy of the files at each message you send to an agent. *Go back* in
  Review shows what changed since then with the files of that work chosen, and leaves the ones you
  want as they were. You can undo that too.
- **On your phone.** Turn it on for a session and you can follow it and answer it in the Claude app.
- **Its pull request.** When a session has one, you see beside it whether it was reviewed and how its
  checks go. The checks need [GitHub CLI](https://cli.github.com) signed in.
- **At its time.** A session can begin by itself every hour, every day, on weekdays or once a week,
  while Alibi is open.
- **Pages inside Alibi.** Click one of your servers, or press `Ctrl K` and *Open a page in Alibi*, to
  use it in a tab here. It has a profile of its own. A session can also be started with your own
  Chrome, for pages where you are signed in.
- **Any of them can lead, at the same time.** Claude Code, Codex, OpenCode, Grok and Gemini, each in
  its own terminal with everything it can do, or a model on your computer. Choose one, choose a
  folder, and its session opens signed in as it already is on your computer. See *Which programs*
  below.
- **Every agent at once.** Each session, its subagents and its workers in one list, with what each
  one is doing now, and a line to write to each worker directly. You do not have to ask the
  agent in charge. It is built for 30 agents and measured with 100.
- **Local models as workers.** An agent can hand a task to a model in Ollama or LM Studio, or to
  Codex. Each worker gets its own git branch and folder, waits its turn, and its work is checked
  like anyone else's.
- **It calls you.** While you do something else, Alibi waits beside the clock and tells you when an
  agent asks or a session ends. Close the window and the agents go on, if you want.
- **What it costs.** How full the context of each session is, as a ring beside its name
  that takes a colour when it is almost full, about what it has cost, and
  how much is left of your 5 hour and weekly limits. Every account is in sight at the bottom right,
  each with its own reset. Click there to see them all, with the sessions that use each one.
- **A copy of the project for each session.** Two sessions on the same code do not step on each other:
  each one can have its own branch and folder.
- **Blocks.** Say which commands, files or words no agent may use, in Settings. A program checks them, not a
  model. An agent with a terminal is stopped before it acts, also when a common shell command writes the
  file. Workers and local models are checked when they end their turn, and sent back. Blocks stop mistakes,
  not somebody who looks for a way around them, and text that a shell command writes is not seen in a
  terminal. Without git, words are not looked for in what a worker did.
- **What went wrong this week.** What you sent back, the commands that keep failing and what the blocks
  stopped. An agent can turn it into lint rules, tests and blocks, now or every week. Its blocks do nothing until you say yes.
- **Your services.** Which of the project's servers are up, on which port, and whether one is slow to
  answer.
- **A timeline** you can play back, to see who did what and when, with a mark where you left and a
  list of what was asked, finished and failed since.
- **Sessions from elsewhere.** The Claude Code sessions you opened outside Alibi are listed too, with
  whether they work or wait. Alibi only looks: you answer them where you opened them.
- **Other agents can look in.** A session in another app can ask Alibi what is going on, if you
  let it. See *Other agents* below.
- **Yours to arrange.** Six looks, or one of your own in a small file you can share. Text size,
  room between lines, motion, and your wallpaper or a picture behind the window. Every shortcut can be
  changed, and new sessions start with the model, the effort and the instructions you choose once.

Evidence shows that something happened. It does not show that a test is a good one: an agent can
write a test that proves nothing. When an agent also rewrote a test, Alibi says so and tells you to
read that change first.

## Get it

1. You need Windows 10 or 11 (made and tested on 11), and one of the programs below installed. If you
   are not signed in, its own sign-in opens inside Alibi.
2. Download `Alibi-<version>-windows-x64.zip` from
   [Releases](https://github.com/MarceloEmilioRiveraC/alibi/releases), unzip it anywhere and open `alibi.exe`. Nothing is installed.
3. Press `Ctrl N` and choose a project.

The program is not signed, so Windows shows a warning the first time. Every zip comes with its
SHA-256 so you can check it, and you can also build it yourself (below).

To look around first, `alibi.exe --demo 30` opens a made-up project with 30 agents at work.

### Which programs

<img src="docs/media/programs.webp" alt="Codex, OpenCode, Grok and Gemini opened one after the other from New session, working at the same time in one window, and the Usage panel with all of them" width="960">

| | Claude Code | Codex | OpenCode | Grok | Gemini |
|---|---|---|---|---|---|
| Its own terminal, commands and subagents | yes | yes | yes | yes | yes |
| Steps, files, context, blocks, proof before finishing | yes | yes | yes | yes | yes |
| Allow or deny with a button in Alibi | yes | yes | yes | in its terminal | in its terminal |
| Declares its claims and hands out work through Alibi | yes | yes | yes | no | no |
| Limits of the account in Alibi | yes | yes | those of its models | in its terminal | in its terminal |
| Phone, and your own Chrome | yes | no | no | no | no |

- **Codex** asks once whether it may run the hooks of Alibi. They are how Alibi sees what it does.
- **Grok** and **Gemini** need a click on *Connect* the first time: Alibi writes two files in the folder of
  that program, and adds them to Gemini as an extension. In the sessions you open outside Alibi they tell
  nothing, but Gemini still runs them, and each of its steps takes about a second more.
- **OpenCode** works in version 1 and in version 2.
- Tried with a real account: Claude Code. Codex, OpenCode 2, Grok and Gemini were tried with their real
  programs and a made-up model, and OpenCode 1 with one of its free models. If something does not work,
  [tell us](https://github.com/MarceloEmilioRiveraC/alibi/issues).

Each program is one file or folder in `crates/alibi-agents/src/programs`, and nothing else in Alibi knows them
by name. To add another, write its own and put it in the list there.

### Other agents

Claude Code, Codex or any program that speaks MCP can come into Alibi, on this computer only.
It is off until you turn it on in Settings, *Other agents*. There you can add Alibi to Claude Code
or Codex with a button, and choose what each program may do:

| Level | What it can do |
|---|---|
| **Look** (every new one starts here) | Read plans, steps, verdicts, reports and pictures |
| **Ask** | Also write to an agent, which is told who the message comes from |
| **Work** | Also start sessions in the folders you choose, and stop the ones it started |

No level can accept work, answer a permission or change a setting. A program tells its own name, so
the levels keep honest programs in their place. They do not stop a malicious one that already runs
with your Windows account.

For a script, `alibi.exe status --json` prints what is going on.

### Workers

Workers run through [Codex CLI](https://github.com/openai/codex), local models included, so it has
to be installed with its Windows sandbox set up. Without the sandbox, Codex refuses to run
commands. For a local model, start Ollama or LM Studio with a model loaded.

A worker, or a session with its own copy, starts from your **last commit**. It does not see changes
you have not committed, or files that git ignores, except those the project names in
`.worktreeinclude`. Its work stays in its own branch, uncommitted, until you do something with it.

## How it works

Alibi runs the program you already have, in a real terminal, with your account and settings. It adds
two things to the sessions it opens: hooks that report each step, and, where the program takes it, a
small local server where the agent can declare what it claims. Except for the two files of Grok and
Gemini that you accept, it does not touch their settings, and it never sees your credentials.

Workers and local models run through `codex exec`, without a terminal. You write to them from their
page. They get the same tools from Alibi, plus one to write down their plan.

- Declaring a claim, attaching evidence and reading a worker's result happen without asking you:
  they change nothing in your project.
- Starting a worker or writing to one goes through the permissions of the program that asks for it. If
  your session is in an automatic mode, that program decides by itself.
- **Ask for proof before finishing** (Settings, off by default) sends back an agent that changed
  files without checking them, twice at most.
- **Show me the result** (Settings, on by default) asks an agent that changed files for a short
  report, once, and for a recording if the project shows a page.
- **Permissions** wait up to 12 hours for your click. If you close Alibi, or answer in the terminal,
  the terminal goes on as usual.
- **Copies of files** are in the git of your project, under `refs/alibi/`, and are forgotten with the
  history. Your branch, your commits and what you prepared are not touched. `git log --all` shows
  them, and only `git push --mirror` would send them. Files that look like secrets, files over 20 MB
  and what git ignores are not copied, so they do not go back. In a folder without git there is no
  copy. If git changes line endings, a file that mixes both kinds comes back with one.
- **The phone** uses the remote control of Claude Code. It needs a claude.ai plan, it is off until you
  turn it on, and what that session says goes through the servers of Anthropic.
- **The browser** is the Edge or Chrome you have, hidden. It downloads nothing, and *Forget everything*
  deletes what it is signed in to. A few sites do not let a hidden browser sign in.
- **Recordings** need Microsoft Edge or Chrome. Alibi opens only pages of this computer, with an
  empty profile that it deletes afterwards. The page itself can still load its fonts or scripts
  from the internet. If the agent showed nothing, Alibi opens the page by itself: that is there to
  look at, and does not count as proof. What the page shows is in the film, so do not point it
  at real customer data. A film is deleted when you accept the work, or after 7 days.

Your history stays in `%LOCALAPPDATA%\Alibi`. Alibi has no account, no cloud and no telemetry. If you
let another agent in, what it reads goes wherever that agent sends its conversation. Values
that look like secrets are removed before anything is written. Finished work is forgotten after 30
days, or whenever you choose.

## Keys

| | | | |
|---|---|---|---|
| `A` | Accept | `Ctrl 1` `2` `3` `4` | Work, Review, Agents, Timeline |
| `R` | Check again | `Ctrl K` | Find or run anything |
| `S` | Send back | `Ctrl N` | New session |
| `J` `K` | Next and previous work | `Ctrl ,` | Settings |
| `↑` `↓` | Next and previous claim | `Ctrl Shift T` | Next look |
| `C` | Comment on a line of the change | `Ctrl Z` | Take back an accept, an archive, a comment or going back |
| `N` | Next one that needs you, `Enter` answers | `F1` | Every shortcut |
| `V` | Mark a file of the change as read | | |
| `Tab` | Next control | `Esc` | Close what is open |
| `Ctrl B` | Hide or show the side bar | `←` `→` | In the Timeline, to the step before and after |

You can change them in Settings, *Shortcuts*.

Inside a terminal the keys belong to the agent: `Shift Tab` changes the permission mode of Claude Code, for example,
as in any terminal. Find and new session are `Ctrl Shift K` and `Ctrl Shift N` there, and `F6` takes
you out.

## Size and speed

Measured on 2026-12-26 on one Windows 11 computer, with the release build:

| | |
|---|---|
| Opens in | 0.34 to 0.58 s (1.4 s the first time) |
| Memory | 76 to 80 MB with 30 agents, 82 to 91 MB with 100, 136 MB with a history of 516,000 steps |
| Processor, with 30 agents at work | 1.9 to 2.6 % of one core in Review |
| Processor, watching 100 agents at work | 4.6 to 5.3 % of one core |
| Zip | 15 MB |

## What it does not do

- Windows only.
- Agents that work in the cloud of a company stay there. Alibi shows the sessions of this computer.
- Local models and workers have no terminal here.
- A small local model can lead, but it plans worse than it works. Give it short tasks.
- Recordings show web pages. A program with its own window is not filmed.
- It recognises the usual test, build, lint and type commands. A check it does not know counts as a
  command that ran, not as proof.
- It never commits by itself: you press **Commit**, read the message and choose the files. It does not
  push or merge.

## Build it

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```powershell
cargo run --release -p alibi-app
```

`python tools/package.py` makes the zip. It expects `conpty.dll` and `OpenConsole.exe` from
[Windows Terminal](https://github.com/microsoft/terminal) in `tools/conpty`. Run with `cargo`,
Alibi uses the console that comes with Windows.

| Crate | What it holds |
|---|---|
| `alibi-core` | Agents, tasks, claims, evidence and how a verdict is reached |
| `alibi-evidence` | Reading commands and their output, watching files, running checks again, filming pages |
| `alibi-agents` | Sessions, hooks, the local server, and workers |
| `alibi-recorder` | Writing it all down without slowing the window |
| `alibi-store` | The history, in SQLite |
| `alibi-app` | The window, with [GPUI](https://gpui.rs) |

## Where it comes from

Alibi was called **pitwall**: a portable terminal set up for watching agents. That version is kept
under the tag [`terminal-v1`](https://github.com/MarceloEmilioRiveraC/alibi/tree/terminal-v1). MIT licensed, see [LICENSE](LICENSE). A personal project by
[Marcelo Rivera](https://github.com/MarceloEmilioRiveraC).
