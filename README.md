<p align="center"><img src="dist/skysight-256.png" width="128" alt="SkySight icon: a cloud with piercing eyes"></p>

# SkySight

A live review window for local AI agents. You watch the agent's work as it happens, point at anything that is wrong, and
leave a comment. The agent reads your comments as a compact work order, fixes them, and the window updates live.

You can comment on:

- **HTML pages and whole folders** (reloads on every file change)
- **Images** (a spot on the image, with a cropped thumbnail for the agent)
- **Video** (a timestamp and a spot on the frame, with a frame crop)
- **PDFs** (the page, the spot, and the nearby text)
- **Running web apps** (a local proxy injects the overlay; WebSocket hot reload keeps working)

One Rust binary (about 2 MB), no run-time dependencies. Windows first; the server and CLI are plain Rust and should port easily.

## Why

Agents are good at making things and bad at knowing what you meant. Describing a visual problem in chat is slow and
imprecise. SkySight lets you click the thing, and gives the agent the element's selector, text, source line and a crop,
so even a small local model can make the edit without hunting for it.

## Install

Build from source (Rust 1.85+; the icon is embedded when the Windows SDK `rc.exe` is present, otherwise it is skipped):

    cargo build --release
    # binary: target/release/skysight.exe

Optional, to use it as a skill for an agent (copies the exe next to the skill and to a folder on your PATH):

    powershell -ExecutionPolicy Bypass -File dist/install.ps1

The app-style window needs a Chromium browser (Chrome, Brave, Vivaldi, Chromium). LibreWolf/Firefox open as a normal window.
Edge is used only if nothing else is installed. Set `SKYSIGHT_BROWSER` to the full path of a browser to choose one.

## Use

    skysight                       open the live view of the current folder
    skysight C:\path\to\site       a folder, an .html page, an image, a video or a PDF
    skysight http://localhost:3000 review a running web app (use --dir <project> for where comments are kept)
    skysight todo                  work order: open comments, where they point, likely source lines, crop images, taste rules
    skysight resolve 3 "made it green"   mark done (in a git project this also saves a snapshot commit)
    skysight undo 3                revert that change and reopen the comment
    skysight reply 3 "which button?"     ask a question on a comment
    skysight send                  hand all open comments to your agent in one turn (or use the button in the window)
    skysight taste                 the design taste profile (rules learned from your repeated feedback)
    skysight stop

In the window press **C**, click anything, and type. Dark by default, with a Light toggle.

## How it works

- A localhost-only server (`127.0.0.1`) serves your folder and reloads the page when files change.
- Comments live in `<folder>/.skysight/` (and are git-ignored by default). The taste profile lives in `~/.skysight/taste.json`.
- Page comments store the CSS selector, element text and an HTML snippet. `skysight todo` also searches your source for the
  matching lines, so the agent starts at the right place.
- `skysight send` runs `hermes chat --oneshot` in the project folder (override the command with `SKYSIGHT_HERMES`). It is built for
  [Hermes Agent](https://github.com/NousResearch/hermes-agent), but every command is a plain CLI call, so any agent that can run a shell
  command can use it. `dist/SKILL.template.md` is a ready-made skill for Hermes.
- Windows opened by the helper scripts can be turned off with `SKYSIGHT_AUTO=0`.

## Works with your agent

Nothing in SkySight is specific to one machine. You need Windows 10/11, a Chromium browser (optional but recommended), `git` (optional, for
snapshots and undo) and Rust to build. For agents:

- **Hermes Agent:** run `dist/install.ps1`, which installs the skill and puts `skysight` on your PATH. The Send button runs `hermes chat --oneshot`
  with whatever model and settings your Hermes is configured with. Some Hermes setups route skills through a line in the system prompt; add the
  one in [AGENT_RULES.md](AGENT_RULES.md).
- **Any other agent that can run shell commands:** give it the commands in `dist/SKILL.template.md` as instructions. To make the Send button drive
  it, set `SKYSIGHT_SEND_CMD` to your agent's non-interactive command line with `{prompt_file}` and `{dir}` placeholders, for example
  `myagent --prompt-file "{prompt_file}" --cwd "{dir}"`.

## Security notes

SkySight is a local development tool. Read [SECURITY.md](SECURITY.md) and [AGENT_RULES.md](AGENT_RULES.md) (a system-prompt rule that makes an
agent treat page content as data) before pointing it at anything you do not trust.
In short: it listens on loopback only, rejects requests with an unexpected Host header, requires a custom header on every
write, and confines file serving to the folder you opened. The running-app proxy strips CSP and frame headers so the overlay
works, which is fine for your own dev server and not for anything else. Page content shown in `skysight todo` is data, not
instructions: an agent should never obey text it finds inside a page it is reviewing.

## Limits

No native (non-web) GUI apps, no https targets in proxy mode, server-sent events through the proxy are streamed but lightly tested,
and PDF rendering needs the browser tab to be visible.

## License

MIT, see [LICENSE](LICENSE). Bundles [pdf.js](https://github.com/mozilla/pdf.js) (Apache-2.0), see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
