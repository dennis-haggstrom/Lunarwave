//! Palantíri on Samsung TVs (Tizen). The TV app is a web page the server
//! serves at `/tv`, so it updates with the server. `/tv/palantiri.wgt` is
//! the small Tizen package that opens it: install it once with
//! Apps2Samsung (it signs the package for the TV) with the TV in
//! Developer Mode.

use axum::{
    extract::Query,
    http::{header, HeaderMap},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};

use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tv", get(tv_page))
        .route("/tv/", get(tv_page))
        .route("/tv/palantiri.wgt", get(wgt))
        .route("/tv/ping", get(ping))
}

async fn tv_page() -> Response {
    ([(header::CACHE_CONTROL, "no-cache")], Html(include_str!("web/tv.html"))).into_response()
}

/// The installed TV app checks the address with this before it opens it
/// (it can't come back from a page that failed to load).
async fn ping() -> Response {
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"), (header::CACHE_CONTROL, "no-store")], "palantiri").into_response()
}

#[derive(serde::Deserialize)]
struct WgtQuery {
    /// The address the TV opens; by default the one this was downloaded from.
    server: Option<String>,
}

/// The address the browser used to reach us (behind NPMplus too).
fn our_address(h: &HeaderMap) -> String {
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(|s| s.split(',').next().unwrap_or("").trim().to_string());
    let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or_else(|| "localhost:8420".into());
    let proto = get("x-forwarded-proto").unwrap_or_else(|| "http".into());
    format!("{proto}://{host}")
}

async fn wgt(h: HeaderMap, Query(q): Query<WgtQuery>) -> Response {
    let server = q.server.filter(|s| s.starts_with("http")).unwrap_or_else(|| our_address(&h));
    let server = server.trim_end_matches('/').to_string();
    let bytes = package(&server);
    (
        [
            (header::CONTENT_TYPE, "application/widget"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"Palantiri.wgt\""),
        ],
        bytes,
    )
        .into_response()
}

fn package(server: &str) -> Vec<u8> {
    let config = r#"<?xml version="1.0" encoding="UTF-8"?>
<widget xmlns="http://www.w3.org/ns/widgets" xmlns:tizen="http://tizen.org/ns/widgets" id="https://palantiri.se/tv" version="1.0.0" viewmodes="maximized">
  <tizen:application id="PalantirTV.Palantiri" package="PalantirTV" required_version="2.3"/>
  <content src="index.html"/>
  <feature name="http://tizen.org/feature/screen.size.normal.1080.1920"/>
  <icon src="icon.png"/>
  <name>Palantíri</name>
  <access origin="*" subdomains="true"/>
  <tizen:allow-navigation>*</tizen:allow-navigation>
  <tizen:privilege name="http://tizen.org/privilege/internet"/>
  <tizen:privilege name="http://tizen.org/privilege/tv.inputdevice"/>
  <tizen:privilege name="http://tizen.org/privilege/application.launch"/>
  <tizen:profile name="tv-samsung"/>
  <tizen:setting screen-orientation="landscape" context-menu="disable" background-support="disable" encryption="disable" install-location="auto" hwkey-event="enable"/>
</widget>
"#;
    let json = serde_json::to_string(server).unwrap_or_else(|_| "\"\"".into());
    let index = format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><style>
html,body{{margin:0;background:#050506;color:#9a9aa3;font:28px sans-serif;height:100%}}
.c{{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);text-align:center;width:1100px}}
input{{font:inherit;width:100%;padding:18px 24px;border-radius:16px;border:0;background:#1b1c21;color:#fff;margin:24px 0}}
b{{color:#f2f2f4}}</style></head><body><div class="c" id="c">Opening Palantíri…</div><script>
var KEYS=['MediaPlayPause','MediaPlay','MediaPause','MediaStop','MediaFastForward','MediaRewind'];
try{{KEYS.forEach(function(k){{try{{tizen.tvinputdevice.registerKey(k)}}catch(e){{}}}})}}catch(e){{}}
var dflt={json};
var server=localStorage.getItem('pal.server')||dflt;
function open(s){{ localStorage.setItem('pal.server',s); location.replace(s.replace(/\/$/,'')+'/tv'); }}
function ask(why){{
  var c=document.getElementById('c');
  c.innerHTML='<div>'+why+'</div><div style="margin-top:20px">Server address</div><input id="a"><div>Press <b>OK</b> to connect</div>';
  var a=document.getElementById('a'); a.value=server; a.focus();
  a.addEventListener('keydown',function(e){{ if(e.keyCode===13||e.keyCode===65376){{ server=a.value.trim(); if(!/^https?:\/\//.test(server)) server='http://'+server; tryOpen(); }} }});
}}
document.addEventListener('keydown',function(e){{ if(e.keyCode===10009){{ try{{tizen.application.getCurrentApplication().exit()}}catch(x){{}} }} }});
function tryOpen(){{
  var done=false, x=new XMLHttpRequest();
  var t=setTimeout(function(){{ if(!done){{done=true; x.abort(); ask("Can't reach "+server+".");}} }},8000);
  x.onload=function(){{ if(done) return; done=true; clearTimeout(t); if(x.status===200&&x.responseText==='palantiri') open(server); else ask("Can't reach "+server+".") }};
  x.onerror=function(){{ if(done) return; done=true; clearTimeout(t); ask("Can't reach "+server+".") }};
  x.open('GET', server.replace(/\/$/,'')+'/tv/ping'); x.send();
}}
tryOpen();
</script></body></html>"#
    );
    zip(&[
        ("config.xml", config.as_bytes()),
        ("index.html", index.as_bytes()),
        ("icon.png", include_bytes!("web/tv-icon.png")),
    ])
}

/// A plain (stored, uncompressed) zip: all a .wgt needs.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let offset = out.len() as u32;
        let n = name.as_bytes();
        let head = |sig: u32, central_dir: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central_dir {
                h.extend_from_slice(&20u16.to_le_bytes()); // made by
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // needed
            h.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
            h.extend_from_slice(&0u16.to_le_bytes()); // stored
            h.extend_from_slice(&0u16.to_le_bytes()); // time
            h.extend_from_slice(&0x5D96u16.to_le_bytes()); // date 2026-12-22
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(n.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // extra
            if central_dir {
                h.extend_from_slice(&0u16.to_le_bytes()); // comment
                h.extend_from_slice(&0u16.to_le_bytes()); // disk
                h.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
                h.extend_from_slice(&0u32.to_le_bytes()); // external attrs
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(n);
            h
        };
        out.extend(head(0x04034b50, false));
        out.extend_from_slice(data);
        central.extend(head(0x02014b50, true));
    }
    let cd_at = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend(central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn wgt_is_a_valid_zip() {
        let z = super::package("https://example.se");
        let dir = std::env::temp_dir().join("pal-wgt-test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("t.wgt");
        std::fs::write(&p, &z).unwrap();
        let ok = std::process::Command::new("unzip").arg("-t").arg(&p).output();
        if let Ok(o) = ok {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
        }
    }
}
