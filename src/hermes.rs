//! "Send to Hermes": run one Hermes turn over the open comments, in the background, and track it.
use crate::store::{add_activity, cdir, ensure_dir, load_comments, load_run, now_secs, save_run};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

pub fn send(root: &Path) -> Result<u64, String> {
    let run = load_run(root);
    if run["running"].as_bool() == Some(true) && now_secs().saturating_sub(run["started"].as_u64().unwrap_or(0)) < 1500 {
        return Err("Hermes is already working on this".into());
    }
    let before: Vec<(u64, usize)> = load_comments(root).iter().filter(|c| c["status"] == "open").map(|c| (c["id"].as_u64().unwrap_or(0), c["replies"].as_array().map(|a| a.len()).unwrap_or(0))).collect();
    let open = before.len();
    if open == 0 {
        return Err("no open comments".into());
    }
    ensure_dir(root);
    let prompt = format!(
        "I left {open} open comment(s) for this project in SkySight. Use the skysight skill: run `skysight todo`, apply the clear ones, ask one question with `skysight reply` on any vague one, \
         and resolve what you changed with `skysight resolve <id> \"what changed\"`. Do only what the comments ask. If an edit fails with \"could not find a match\", re-read the file first (it may use CRLF line endings or a BOM) and edit one line at a time. \
         For a comment on a PDF, image or video: only change the file if you can find the script, HTML or project file that made it (look in the same folder and its parent, at most 2 commands). If you cannot find a source, do NOT hand-edit the binary file: \
         use `skysight reply <id>` to ask ONE question (where is the source file, or should it be rebuilt from scratch?) and move on. After two failed attempts at the same thing, stop, reply on that comment with what failed, and continue with the next comment. \
         Post one line with `skysight note` when you finish."
    );
    let pf = cdir(root).join("send_prompt.txt");
    fs::write(&pf, prompt).map_err(|e| e.to_string())?;
    let log = fs::File::create(cdir(root).join("last_run.txt")).map_err(|e| e.to_string())?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;
    // SKYSIGHT_SEND_CMD makes this work with any agent: a command line with {prompt_file} and {dir} placeholders (quote them yourself),
    // e.g.  myagent --prompt-file "{prompt_file}" --cwd "{dir}".  Without it the Hermes Agent CLI is used.
    let mut cmd = if let Ok(tpl) = std::env::var("SKYSIGHT_SEND_CMD") {
        let line = tpl.replace("{prompt_file}", &pf.to_string_lossy()).replace("{dir}", &root.to_string_lossy());
        #[cfg(windows)]
        let mut c = {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("cmd");
            c.arg("/C").raw_arg(&line); // raw: Rust's own quoting would mangle the user's quotes for cmd.exe
            c
        };
        #[cfg(not(windows))]
        let mut c = {
            let mut c = Command::new("sh");
            c.args(["-c", &line]);
            c
        };
        c.current_dir(root);
        c
    } else {
        let exe = std::env::var("SKYSIGHT_HERMES").unwrap_or_else(|_| "hermes".into());
        let mut c = Command::new(exe);
        c.args(["chat", "--query-file", &pf.to_string_lossy(), "--oneshot", "-Q", "--in", &root.to_string_lossy(), "--max-turns", "30", "--run-budget", "600"]);
        // A lean toolset: Hermes's default toolsets cost about 32k tokens before the first word, half of a 64k local model's window.
        // SKYSIGHT_TOOLSETS overrides the list ("all" keeps Hermes's defaults); SKYSIGHT_SKILL names the skill to preload ("" = none).
        let tools = std::env::var("SKYSIGHT_TOOLSETS").unwrap_or_else(|_| "terminal,file,skills".into());
        if !tools.is_empty() && tools != "all" {
            c.args(["-t", &tools]);
        }
        let skill = std::env::var("SKYSIGHT_SKILL").unwrap_or_else(|_| "skysight".into());
        if !skill.is_empty() {
            c.args(["-s", &skill]);
        }
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log2));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start hermes: {e}"))?;
    let pid = child.id() as u64;
    save_run(root, &json!({"running": true, "started": now_secs(), "pid": pid, "open": open}));
    add_activity(root, "skysight", &format!("sent {open} comment(s) to Hermes"));
    let root2 = root.to_path_buf();
    thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let after = load_comments(&root2);
        let left = after.iter().filter(|c| c["status"] == "open").count();
        let resolved = before.iter().filter(|(id, _)| after.iter().any(|c| c["id"].as_u64() == Some(*id) && c["status"] == "resolved")).count();
        let asked = before.iter().filter(|(id, n)| after.iter().any(|c| c["id"].as_u64() == Some(*id) && c["status"] == "open" && c["replies"].as_array().map(|a| a.len()).unwrap_or(0) > *n)).count();
        let untouched = open.saturating_sub(resolved + asked);
        save_run(&root2, &json!({"running": false, "finished": now_secs(), "exit": code, "open_after": left, "resolved": resolved, "asked": asked, "untouched": untouched}));
        add_activity(&root2, "skysight", &format!("Hermes finished (exit {code}): {resolved} resolved, {asked} asked a question, {untouched} untouched"));
    });
    Ok(pid)
}
