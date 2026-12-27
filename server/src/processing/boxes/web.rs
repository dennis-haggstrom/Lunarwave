//! Boxes that send messages, and boxes for the web.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Client, RequestBuilder, Response};
use serde_json::json;
use tokio::io::AsyncWriteExt;

use super::files::{Go, Set};
use super::{script, text};

/// The app's name only: services learn nothing about whose server it is.
pub fn client(secs: u64) -> anyhow::Result<Client> {
    Ok(Client::builder().user_agent("Lunarwave/0.1").connect_timeout(Duration::from_secs(20)).timeout(Duration::from_secs(secs)).build()?)
}

/// Sends it, and says who answered when it went wrong. Never the address:
/// some have a key in them.
pub async fn sent(q: RequestBuilder, who: &str) -> anyhow::Result<Response> {
    let res = q.send().await.map_err(|e| e.without_url()).with_context(|| format!("could not reach {who}"))?;
    let status = res.status();
    if !status.is_success() {
        let said = body(res, 4096).await.map(|b| String::from_utf8_lossy(&b).chars().take(200).collect::<String>()).unwrap_or_default();
        bail!("{who} answered {status}: {}", said.trim());
    }
    Ok(res)
}

/// What was answered, at most this much of it.
pub async fn body(mut res: Response, most: usize) -> anyhow::Result<Vec<u8>> {
    let mut b = Vec::new();
    while let Some(c) = res.chunk().await.map_err(|e| e.without_url())? {
        b.extend_from_slice(&c[..c.len().min(most - b.len())]);
        if b.len() >= most {
            break;
        }
    }
    Ok(b)
}

/// The address in a box, without the slash at the end.
pub(super) fn server(b: &Set<'_, '_>, k: &str) -> anyhow::Result<String> {
    let s = b.text(k);
    ensure!(!s.is_empty(), "the box has no {k} filled in");
    ensure!(s.starts_with("http://") || s.starts_with("https://"), "the address has to begin with http:// or https://");
    Ok(s.trim_end_matches('/').to_string())
}

/// The part of an address after the last slash, as a file's name.
fn name_in(url: &str) -> String {
    let p = url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let after = p.split_once("//").map_or(p, |x| x.1);
    let Some((_, n)) = after.rsplit_once('/') else { return "download".into() };
    let bytes = n.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        match (bytes[i], n.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => {
                out.push(c);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    let n = text::file_name(&String::from_utf8_lossy(&out));
    if n.is_empty() || n.starts_with('.') { "download".into() } else { n }
}

/// Every link of a kind in a web page, whole and once each.
fn links(html: &str, pictures: bool, base: Option<&reqwest::Url>) -> Vec<String> {
    let find = if pictures { r#"(?is)<img\b[^>]*?\ssrc\s*=\s*(?:"([^"]*)"|'([^']*)')"# } else { r#"(?is)<a\b[^>]*?\shref\s*=\s*(?:"([^"]*)"|'([^']*)')"# };
    let mut out: Vec<String> = Vec::new();
    for c in regex::Regex::new(find).expect("a pattern").captures_iter(html) {
        let l = c.get(1).or(c.get(2)).map_or("", |m| m.as_str()).trim().replace("&amp;", "&");
        if l.is_empty() || ["#", "data:", "javascript:", "mailto:"].iter().any(|x| l.starts_with(x)) {
            continue;
        }
        let l = base.and_then(|b| b.join(&l).ok()).map_or(l, |u| u.to_string());
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let kind = b.m.kind.clone();
    match kind.as_str() {
        "html_image_parser" | "html_link_parser" => {
            let pictures = kind == "html_image_parser";
            let from = b.text("file");
            let (html, base) = if from.starts_with("http") {
                let res = sent(client(60)?.get(&from), "the web page").await?;
                let base = res.url().clone();
                (body(res, 20 << 20).await?, Some(base))
            } else {
                let p = b.path_or("file", &b.r.work)?;
                ensure!(tokio::fs::metadata(&p).await.with_context(|| format!("there is nothing at {}", p.display()))?.len() < 50 << 20, "the web page is too big");
                // The page was downloaded: links count from where it was.
                let base = b.r.vars.get("Url").and_then(|u| reqwest::Url::parse(u).ok());
                (tokio::fs::read(&p).await?, base)
            };
            let want = b.text("pattern");
            let found: Vec<String> = links(&String::from_utf8_lossy(&html), pictures, base.as_ref()).into_iter().filter(|l| text::matches(l, &want)).collect();
            b.r.log.line(format!("Found {}", found.len()));
            b.r.vars.set(if pictures { "ImageUrls" } else { "Links" }, found.join("\n"));
            return b.yn(!found.is_empty());
        }
        "downloader" => {
            // PathBuf makes "https://" into "https:/" when it is put together.
            let url = b.text("url");
            let u = reqwest::Url::parse(&url).context("that isn't a web address")?;
            ensure!(matches!(u.scheme(), "http" | "https"), "that isn't a web address");
            if b.r.would("download the address".into()) {
                return next;
            }
            let mut res = sent(client(12 * 3600)?.get(u), "the address").await?;
            let called = res.headers().get("content-disposition").and_then(|h| h.to_str().ok()).and_then(|h| regex::Regex::new(r#"(?i)filename="?([^";]+)"#).expect("a pattern").captures(h).map(|c| text::file_name(&c[1])));
            let mut name = called.filter(|n| !n.is_empty() && !n.starts_with('.')).unwrap_or_else(|| name_in(res.url().as_str()));
            if !name.contains('.') && res.headers().get("content-type").is_some_and(|t| t.as_bytes().starts_with(b"text/html")) {
                name += ".html";
            }
            let at = b.r.fresh_named(&name).await?;
            let mut f = tokio::fs::File::create(&at).await?;
            let (all, mut got, mut told) = (res.content_length().unwrap_or(0), 0u64, std::time::Instant::now());
            while let Some(c) = res.chunk().await.map_err(|e| e.without_url())? {
                f.write_all(&c).await?;
                got += c.len() as u64;
                if told.elapsed() > Duration::from_secs(1) {
                    told = std::time::Instant::now();
                    b.r.stopped()?;
                    if all > 0 {
                        super::super::set_live(b.r.s, b.r.job.id, |l| l.percent = 100.0 * got as f64 / all as f64).await;
                    }
                }
            }
            f.flush().await?;
            ensure!(all == 0 || got == all, "the download stopped after {got} of {all} bytes");
            b.r.vars.set("Url", url);
            if b.text("folder").is_empty() {
                b.r.set_work(at).await;
            } else {
                let to = b.path("folder")?.join(&name);
                b.r.save_beside(&at, &to).await?;
                b.r.set_work(to.clone()).await;
                b.r.placed = Some(to);
            }
        }
        "web_request" => {
            let url = server(b, "url")?;
            let method = reqwest::Method::from_bytes(b.text("method").as_bytes())?;
            if method != reqwest::Method::GET && b.r.would(format!("send a {method} request")) {
                return next;
            }
            let mut q = client(120)?.request(method, url);
            for l in text::lines(&b.r.vars.fill(&b.raw("headers"))) {
                let (k, v) = l.split_once(':').context("headers are written as name: value")?;
                q = q.header(HeaderName::from_bytes(k.trim().as_bytes())?, HeaderValue::from_str(v.trim())?);
            }
            let text = b.r.vars.fill(&b.raw("body"));
            if !text.is_empty() {
                if !b.raw("headers").to_lowercase().contains("content-type") && text.trim_start().starts_with(['{', '[']) {
                    q = q.header("content-type", "application/json");
                }
                q = q.body(text);
            }
            let res = q.send().await.map_err(|e| e.without_url()).context("could not reach the address")?;
            let status = res.status();
            let said = String::from_utf8_lossy(&body(res, 1 << 20).await?).to_string();
            b.r.log.line(format!("Answered {status}"));
            b.r.vars.set("web.StatusCode", status.as_u16());
            b.r.vars.set("web.Body", said);
            ensure!(status.is_success(), "the address answered {status}");
        }
        "nextcloud_upload" => {
            let (s, user, password) = (server(b, "server")?, b.text("user"), b.text("password"));
            let name = super::files::name_of(&b.r.work);
            let there = b.text("remote_path");
            let mut parts: Vec<&str> = there.split('/').filter(|p| !p.is_empty() && *p != "..").collect();
            if b.r.would(format!("upload {name} to Nextcloud")) {
                return next;
            }
            let http = client(12 * 3600)?;
            let mut at = reqwest::Url::parse(&format!("{s}/remote.php/dav/files/"))?;
            let push = |at: &mut reqwest::Url, p: &str| {
                at.path_segments_mut().map_err(|()| anyhow::anyhow!("that isn't a web address"))?.pop_if_empty().push(p);
                anyhow::Ok(())
            };
            push(&mut at, &user)?;
            parts.push(&name);
            for (i, p) in parts.iter().enumerate() {
                push(&mut at, p)?;
                if i + 1 < parts.len() {
                    // 405: the folder is there already.
                    let res = http.request(reqwest::Method::from_bytes(b"MKCOL")?, at.clone()).basic_auth(&user, Some(&password)).send().await.map_err(|e| e.without_url()).context("could not reach Nextcloud")?;
                    ensure!(res.status().is_success() || res.status().as_u16() == 405, "Nextcloud answered {}", res.status());
                }
            }
            let f = tokio::fs::File::open(&b.r.work).await?;
            let size = f.metadata().await?.len();
            let q = http.put(at).basic_auth(&user, Some(&password)).header("content-length", size).body(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(f)));
            sent(q, "Nextcloud").await?;
        }
        _ => return message(b, &kind).await,
    }
    next
}

async fn message(b: &mut Set<'_, '_>, kind: &str) -> anyhow::Result<Go> {
    let (title, said) = (b.text("title"), b.text("text"));
    let name = super::spec(kind).map_or("", |s| s.name[0].as_str());
    if b.r.would(format!("send a message ({name})")) {
        return Ok(Go::Out(0));
    }
    ensure!(!said.is_empty() || !title.is_empty(), "the message is empty");
    let whole = if title.is_empty() { said.clone() } else { format!("{title}\n{said}") };
    let http = client(60)?;
    let q = match kind {
        "notification" => {
            crate::activity::alert(&b.r.s.db, "processing", said).await;
            return Ok(Go::Out(0));
        }
        "email" => {
            email(b, &said).await?;
            return Ok(Go::Out(0));
        }
        "apprise" => http.post(server(b, "url")?).json(&json!({"title": title, "body": said, "tag": b.list("tags").join(","), "type": b.text("level").replace("error", "failure")})),
        "discord" => http.post(server(b, "webhook")?).json(&json!({
            "embeds": [{"title": title.chars().take(250).collect::<String>(), "description": said.chars().take(4000).collect::<String>()}],
            // A file's name must not call on everybody.
            "allowed_mentions": {"parse": []},
        })),
        "gotify" => http.post(format!("{}/message", server(b, "server")?)).header("X-Gotify-Key", b.text("token")).json(&json!({"title": title, "message": said, "priority": b.int("priority", 5)})),
        "pushbullet" => http.post("https://api.pushbullet.com/v2/pushes").header("Access-Token", b.text("token")).json(&json!({"type": "note", "title": title, "body": said})),
        "pushover" => {
            let p = b.num("priority").unwrap_or(0.0).clamp(-2.0, 2.0) as i64;
            let mut j = json!({"token": b.text("token"), "user": b.text("user_key"), "title": title, "message": whole_or(&said, &title), "priority": p});
            if p == 2 {
                // Pushover wants to know how long to go on for.
                (j["retry"], j["expire"]) = (json!(60), json!(3600));
            }
            http.post("https://api.pushover.net/1/messages.json").json(&j)
        }
        "telegram" => {
            let token = b.text("token");
            ensure!(token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')), "that isn't a Telegram bot token");
            http.post(format!("https://api.telegram.org/bot{token}/sendMessage")).json(&json!({"chat_id": b.text("chat"), "text": whole.chars().take(4000).collect::<String>()}))
        }
        other => bail!("nothing knows how to run the box {other}"),
    };
    sent(q, name).await?;
    Ok(Go::Out(0))
}

fn whole_or<'x>(a: &'x str, b: &'x str) -> &'x str {
    if a.is_empty() { b } else { a }
}

/// With curl, which speaks to mail servers. The password goes in a file only
/// the server can read, not on the command line.
async fn email(b: &mut Set<'_, '_>, said: &str) -> anyhow::Result<()> {
    let line = |t: String| t.replace(['\r', '\n'], " ");
    let (smtp, user, from, to) = (b.text("smtp"), b.text("user"), line(b.text("from")), b.list("to"));
    ensure!(!smtp.is_empty() && !from.is_empty() && !to.is_empty(), "the box needs a mail server, a From and a To");
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let subject = b64.encode(line(b.text("subject")));
    let mail = b64.encode(said).as_bytes().chunks(76).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("\r\n");
    let mail = format!("From: {from}\r\nTo: {}\r\nSubject: =?utf-8?B?{subject}?=\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{mail}\r\n", line(to.join(", ")));
    let quote = |t: &str| t.replace('\\', "\\\\").replace('"', "\\\"").replace(['\r', '\n'], "");
    let bare = |a: &str| a.rsplit_once('<').map_or(a, |x| x.1.trim_end_matches('>')).trim().to_string();
    let port = smtp.rsplit_once(':').and_then(|p| p.1.parse::<u16>().ok());
    let url = if smtp.contains("://") { smtp.clone() } else { format!("{}://{smtp}", if port == Some(465) { "smtps" } else { "smtp" }) };
    ensure!(url.starts_with("smtp://") || url.starts_with("smtps://"), "the mail server's address begins with smtp:// or smtps://, or is only its name");
    let mut c = format!("url = \"{}\"\nmail-from = \"{}\"\n", quote(&url), quote(&bare(&from)));
    for t in &to {
        c += &format!("mail-rcpt = \"{}\"\n", quote(&bare(t)));
    }
    if !user.is_empty() {
        // Never a password in the open.
        c += &format!("user = \"{}:{}\"\nssl-reqd\n", quote(&user), quote(&b.text("password")));
    }
    let base = std::env::temp_dir().join(format!("lunarwave-mail-{}", crate::unique()));
    let (conf, letter) = (base.with_extension("conf"), base.with_extension("eml"));
    b.r.temps.extend([conf.clone(), letter.clone()]);
    c += &format!("upload-file = \"{}\"\n", letter.display());
    secret_file(&conf, c.as_bytes()).await?;
    secret_file(&letter, mail.as_bytes()).await?;
    script::tool("curl", &["-sS".into(), "--max-time".into(), "120".into(), "-K".into(), conf.display().to_string()], 180, b.r).await?;
    let _ = tokio::fs::remove_file(conf).await;
    Ok(())
}

async fn secret_file(p: &Path, b: &[u8]) -> anyhow::Result<()> {
    let mut f = tokio::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p).await?;
    f.write_all(b).await?;
    f.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_links_and_names() {
        let base = reqwest::Url::parse("https://a.example/x/y.html").unwrap();
        let html = r#"<a class="q" href="b.mkv?a=1&amp;b=2">x</a><A HREF='/c'>y</A><a href="b.mkv?a=1&amp;b=2">x</a><img alt=q src="p.png"><a href="javascript:x()">z</a>"#;
        assert_eq!(links(html, false, Some(&base)), ["https://a.example/x/b.mkv?a=1&b=2", "https://a.example/c"]);
        assert_eq!(links(html, true, Some(&base)), ["https://a.example/x/p.png"]);
        assert_eq!(name_in("https://a.example/x/My%20film.mkv?x=1"), "My film.mkv");
        assert_eq!(name_in("https://a.example"), "download");
    }
}
