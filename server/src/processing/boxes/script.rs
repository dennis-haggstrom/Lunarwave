//! Boxes that run a program or a script, and the Function box.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use rquickjs::{Ctx, Function, Object, Runtime};

use super::files::{Go, Run, Set};
use super::text;

pub const DOCKER: &str = "/var/run/docker.sock";

/// Runs a program and gives what it wrote. Anything but 0 is a mistake.
pub(super) async fn tool(program: &str, args: &[String], secs: u64, r: &mut Run<'_>) -> anyhow::Result<String> {
    Ok(tool_codes(program, args, secs, r, &[0]).await?.1)
}

/// The same with the exit codes that are fine.
pub(super) async fn tool_codes(program: &str, args: &[String], secs: u64, r: &mut Run<'_>, fine: &[i32]) -> anyhow::Result<(i32, String)> {
    let (code, out) = started(program, args, secs, r).await?;
    ensure!(fine.contains(&code), "{program} ended with {code}: {}", out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no message"));
    Ok((code, out))
}

async fn started(program: &str, args: &[String], secs: u64, r: &mut Run<'_>) -> anyhow::Result<(i32, String)> {
    r.stopped()?;
    let mut c = tokio::process::Command::new(program);
    // Keys and passwords the server has are nobody else's business.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("LUNARWAVE_") || k.starts_with("PALANTIRI_") {
            c.env_remove(&*k);
        }
    }
    let child = c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn().with_context(|| format!("could not start {program}"))?;
    let work = child.wait_with_output();
    tokio::pin!(work);
    let until = tokio::time::Instant::now() + Duration::from_secs(secs.max(1));
    let out = loop {
        tokio::select! {
            o = &mut work => break o?,
            () = tokio::time::sleep(Duration::from_secs(1)) => {
                // Dropping it stops the program.
                r.stopped()?;
                ensure!(tokio::time::Instant::now() < until, "{program} took too long (more than {secs} seconds)");
            }
        }
    };
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), said))
}

// ---------- JavaScript ----------

/// Runs JavaScript on its own: no files, no network, a limit on time and
/// memory. Gives back the number it returns and the variables it set.
fn javascript(code: &str, vars: &text::Vars, args: Option<&[String]>) -> anyhow::Result<(serde_json::Value, Vec<String>)> {
    let rt = Runtime::new()?;
    rt.set_memory_limit(64 << 20);
    rt.set_max_stack_size(512 << 10);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    rt.set_interrupt_handler(Some(Box::new(move || std::time::Instant::now() > end)));
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let cx = rquickjs::Context::full(&rt)?;
    let out = cx.with(|cx: Ctx<'_>| -> anyhow::Result<String> {
        let wrong = |e: rquickjs::Error| match cx.catch().into_exception() {
            Some(x) => anyhow::anyhow!("the script: {}", x.message().unwrap_or_default()),
            None => anyhow::anyhow!("the script: {e}"),
        };
        let v = Object::new(cx.clone())?;
        // Like FileFlows: Variables["file.Name"] and Variables.file.Name.
        for (k, x) in &vars.0 {
            v.set(k.as_str(), x.as_str())?;
        }
        let log = Object::new(cx.clone())?;
        for n in ["ILog", "DLog", "WLog", "ELog"] {
            let s = said.clone();
            log.set(n, Function::new(cx.clone(), move |t: rquickjs::Coerced<String>| s.borrow_mut().push(t.0))?)?;
        }
        let g = cx.globals();
        g.set("Variables", v)?;
        g.set("Logger", log)?;
        g.set("__args", args.map(|a| a.to_vec()).unwrap_or_default())?;
        g.set("__code", code)?;
        // The script comes as text, so nothing in it can get out of its function.
        let around = r#"(() => {
            // Names are the same in capitals and small letters.
            const low = o => new Proxy(o, {
                get: (t, k) => typeof k === 'string' && !(k in t) ? t[k.toLowerCase()] : t[k],
                set: (t, k, v) => { t[String(k).toLowerCase()] = v; return true; },
            });
            const plain = Object.assign({}, Variables);
            const vars = low(Variables);
            for (const k of Object.keys(plain)) {
                const p = k.split('.');
                let o = vars;
                for (const x of p.slice(0, -1)) { if (typeof o[x] !== 'object') o[x] = low({}); o = o[x]; }
                if (p.length > 1 && typeof o[p.at(-1)] !== 'object') o[p.at(-1)] = plain[k];
            }
            const Flow = { SetParameter: (k, v) => { vars[k] = v; } };
            const r = new Function('Variables', 'Flow', 'args', __code)(vars, Flow, __args);
            const set = {};
            for (const [k, v] of Object.entries(Variables)) {
                if (v !== null && typeof v !== 'object' && typeof v !== 'function' && plain[k] !== v) set[k] = String(v);
            }
            return JSON.stringify({ r: r === undefined ? null : r, set, args: __args });
        })()"#;
        cx.eval::<String, _>(around).map_err(wrong)
    })?;
    let said = said.borrow().clone();
    Ok((serde_json::from_str(&out)?, said))
}

async fn run_javascript(code: String, r: &mut Run<'_>, args: Option<Vec<String>>) -> anyhow::Result<serde_json::Value> {
    let vars = text::Vars(r.vars.0.clone());
    let (v, said) = tokio::task::spawn_blocking(move || javascript(&code, &vars, args.as_deref())).await??;
    for l in said {
        r.log.line(l);
    }
    for (k, x) in v["set"].as_object().into_iter().flatten() {
        r.vars.set(k, x.as_str().unwrap_or_default());
    }
    Ok(v)
}

/// The Function box: the number it returns is the output, from 1.
pub(super) async fn function(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let v = run_javascript(b.raw("code"), b.r, None).await?;
    let n = match &v["r"] {
        serde_json::Value::Bool(yes) => return Ok(Go::Out(usize::from(!yes))),
        serde_json::Value::Null => 1,
        n => n.as_f64().context("the script has to return a number")? as i64,
    };
    match n {
        0 => Ok(Go::Done),
        n if n < 0 => bail!("the script says this file fails"),
        n => Ok(Go::Out((n as usize - 1).min(b.m.outputs().saturating_sub(1)))),
    }
}

/// The Pre-execute box: a script that may change ffmpeg's arguments.
pub(super) async fn change_args(code: &str, args: Vec<String>, r: &mut Run<'_>) -> anyhow::Result<Vec<String>> {
    let old = args.clone();
    let v = run_javascript(code.to_string(), r, Some(args)).await?;
    let new = if v["r"].is_array() { &v["r"] } else { &v["args"] };
    let new: Vec<String> = serde_json::from_value(new.clone()).context("the script has to give a list of texts")?;
    super::build::safe_changes(&old, &new)?;
    Ok(new)
}

// ---------- scripts ----------

/// Exit code 1 is the first output, 0 ends the flow.
fn by_code(b: &Set<'_, '_>, code: i32) -> anyhow::Result<Go> {
    match code {
        0 => Ok(Go::Done),
        n if n > 0 && n as usize <= b.m.outputs() => Ok(Go::Out(n as usize - 1)),
        n => bail!("the script ended with {n}"),
    }
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let kind = b.m.kind.clone();
    let name = super::spec(&kind).map_or(String::new(), |s| s.name[0].clone());
    if kind == "executor" {
        let (program, args) = (b.text("program"), text::words(&b.raw("arguments")).iter().map(|a| b.r.vars.fill(a)).collect::<Vec<_>>());
        ensure!(!program.is_empty(), "the box has no program filled in");
        if b.r.would(format!("run {program}")) {
            return Ok(Go::Out(0));
        }
        let fine: Vec<i32> = b.list("ok_codes").iter().filter_map(|c| c.parse().ok()).collect();
        let secs = u64::from(b.int("timeout", 3600));
        let (code, out) = tool_codes(&program, &args, secs, b.r, if fine.is_empty() { &[0] } else { &fine }).await?;
        out.lines().take(200).for_each(|l| b.r.log.line(l));
        b.r.vars.set("ExitCode", code);
        b.r.vars.set("Output", out.trim());
        b.r.reread().await;
        return Ok(Go::Out(0));
    }
    if b.r.would(format!("run the box {name}")) {
        return Ok(Go::Out(0));
    }
    if kind == "docker_execute" {
        return docker(b).await;
    }
    let (program, before, ext): (&str, &[&str], &str) = match kind.as_str() {
        "shell_script" => ("bash", &[], "sh"),
        "powershell_script" => ("pwsh", &["-NoProfile", "-NonInteractive", "-File"], "ps1"),
        "batch_script" => ("cmd.exe", &["/c"], "bat"),
        "csharp_script" => ("dotnet-script", &[], "csx"),
        other => bail!("nothing knows how to run the box {other}"),
    };
    let mut code = b.raw("code").replace("\r\n", "\n");
    // A file's name put straight in the script could be read as commands:
    // the script gets it as a word of its own instead, in quotes.
    if ext == "sh" {
        let known = regex::Regex::new(r"\{([A-Za-z][\w.]*)\}").expect("a pattern");
        code = known.replace_all(&code, |c: &regex::Captures| b.r.vars.get(&c[1]).map_or(c[0].to_string(), |v| format!("'{}'", v.replace('\'', r"'\''")))).to_string();
    } else {
        // The others have the variables in their surroundings (FF_file_Name).
        ensure!(!regex::Regex::new(r"\{(file|folder|movie|tv)[\w.]+\}").expect("a pattern").is_match(&code), "write variables as FF_file_FullName from the environment in this kind of script");
    }
    let f = std::env::temp_dir().join(format!("lunarwave-{}.{ext}", crate::unique()));
    tokio::fs::write(&f, code).await?;
    b.r.temps.push(f.clone());
    let mut args: Vec<String> = before.iter().map(|x| x.to_string()).collect();
    args.push(f.display().to_string());
    args.push(b.r.work.display().to_string());
    // Set by env, so a name is never read as a command.
    let mut with: Vec<String> = b.r.vars.0.iter().filter(|(k, v)| k.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_')) && v.len() < 8000).map(|(k, v)| format!("FF_{}={v}", k.replace('.', "_"))).collect();
    with.push(program.to_string());
    with.extend(args);
    let (code, out) = started("env", &with, 6 * 3600, b.r).await?;
    out.lines().take(200).for_each(|l| b.r.log.line(l));
    b.r.vars.set("Output", out.trim());
    b.r.reread().await;
    by_code(b, code)
}

/// Runs a command in a new container, through Docker's socket.
async fn docker(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let image = b.text("docker_image");
    ensure!(!image.is_empty(), "the box has no docker_image filled in");
    let cmd: Vec<String> = text::words(&b.raw("command")).iter().map(|a| b.r.vars.fill(a)).collect();
    let name = format!("lunarwave-{}", crate::unique());
    let body = serde_json::json!({"Image": image, "Cmd": cmd, "HostConfig": {"Binds": b.list("volumes")}});
    let api = |method: &str, path: String, body: Option<String>| {
        let mut a: Vec<String> = ["-sS", "--unix-socket", DOCKER, "-X", method, "-w", "\n%{http_code}"].map(String::from).to_vec();
        if let Some(b) = body {
            a.extend(["-H".into(), "Content-Type: application/json".into(), "--data-raw".into(), b]);
        }
        a.push(format!("http://docker/v1.41{path}"));
        a
    };
    async fn ask(args: Vec<String>, r: &mut Run<'_>) -> anyhow::Result<(u32, String)> {
        let out = tool("curl", &args, 6 * 3600, r).await?;
        let (body, code) = out.trim_end().rsplit_once('\n').unwrap_or(("", &out));
        Ok((code.trim().parse().unwrap_or(0), body.to_string()))
    }
    let make = api("POST", format!("/containers/create?name={name}"), Some(body.to_string()));
    let (mut code, mut said) = ask(make.clone(), b.r).await?;
    if code == 404 {
        // The image isn't there yet.
        let (i, t) = image.rsplit_once(':').filter(|(_, t)| !t.contains('/')).unwrap_or((&image, "latest"));
        ask(api("POST", format!("/images/create?fromImage={}&tag={}", web_word(i), web_word(t)), None), b.r).await?;
        (code, said) = ask(make, b.r).await?;
    }
    ensure!(code == 201, "Docker: {said}");
    let done = async {
        let (code, said) = ask(api("POST", format!("/containers/{name}/start"), None), b.r).await?;
        ensure!(code == 204, "Docker: {said}");
        let (_, said) = ask(api("POST", format!("/containers/{name}/wait"), None), b.r).await?;
        let ended = serde_json::from_str::<serde_json::Value>(&said).ok().and_then(|v| v["StatusCode"].as_i64()).unwrap_or(-1);
        ensure!(ended == 0, "the container ended with {ended}");
        anyhow::Ok(())
    }
    .await;
    // Taken away also when the job was stopped, so not through `ask`.
    let _ = tokio::process::Command::new("curl").args(api("DELETE", format!("/containers/{name}?force=true"), None)).stdout(Stdio::null()).stderr(Stdio::null()).status().await;
    done?;
    b.r.reread().await;
    Ok(Go::Out(0))
}

fn web_word(t: &str) -> String {
    t.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}
