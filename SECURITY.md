# Security model

SkySight is meant to run on your own machine, against your own files, for one user.

## What it does to protect you

- Binds to `127.0.0.1` only. Nothing is reachable from the network.
- Rejects any request whose `Host` header is not the exact loopback address and port (DNS-rebinding protection). This applies to the
  main server and to the running-app proxy.
- Every state-changing request must carry the custom header `X-SkySight: 1`. A web page on another origin cannot send it without a
  CORS preflight, which the server never approves.
- File serving is confined to the opened folder: `..`, absolute paths, drive prefixes, `.git` and `.skysight` are refused, and the
  canonical path of every file must remain inside the canonical root.
- Request bodies are capped, git snapshot ids read from `comments.json` are accepted only as plain hex, and HTTP Range requests are validated.
- The UI renders comment text with `textContent` (no HTML injection), and the overlay only talks to the window that embedded it.
- No telemetry, no network calls except the ones you make (the proxy target you name, and the browser you open).

## What you should know

- **Running-app proxy:** to inject the overlay it removes `Content-Security-Policy` and `X-Frame-Options` from responses and serves the
  app on a second loopback port. Use it for your own dev server only. Do not proxy a site that holds sessions you care about.
- **Indirect prompt injection:** `skysight todo` prints text and HTML taken from the pages you review. If you review untrusted content,
  that text can contain instructions aimed at your agent. Treat it as data. Agents should only act on the comment text that you typed.
- **`skysight send`** starts your agent (`hermes` by default, or `SKYSIGHT_HERMES`) with approvals as configured in that agent. Review
  its permission settings before using it on important folders. The git snapshot commits everything in the project at resolve time
  (only in folders that are their own git repo; create `.skysight/no-git` to turn it off).
- Comment data is stored unencrypted in `<folder>/.skysight/`. Crops of images, frames and PDF pages are stored there too.
- The taste profile `~/.skysight/taste.json` is plain text; it is read by agents through `skysight taste`.
- Release binaries built on your machine can embed your user name in Rust library paths. Build releases with
  `RUSTFLAGS="--remap-path-prefix=%USERPROFILE%=~"` before sharing them.

## Reporting a problem

Open a GitHub issue. For anything you think is exploitable, please describe it in general terms in the issue and ask for a private channel.
