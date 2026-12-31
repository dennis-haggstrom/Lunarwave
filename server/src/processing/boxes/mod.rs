//! The boxes beside Lunarwave's own: everything FileFlows' flow elements do.
//! `catalog.txt` says what each is called, which settings and outputs it has;
//! the flow editor draws them from it. `run` is what goes through a flow that
//! has any of them, box by box, with a working file as in FileFlows. Flows
//! with only Lunarwave's own boxes never come here (flows::plan_at).

mod audio;
mod build;
mod checks;
mod files;
mod images;
mod meta;
mod script;
mod subs;
#[cfg(test)]
mod tests;
mod text;
mod video;
mod web;

pub(super) use files::{inside, run, wanted};

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// A box from the catalog: its type and its settings, as the editor saved them.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct More {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub set: Map<String, Value>,
}

/// How many outputs a box has.
#[derive(Debug, Clone, PartialEq)]
enum Outs {
    Named(Vec<[String; 2]>),
    /// As many as this setting says.
    Count(String),
    /// One for each line in this setting, and one for the rest.
    Lines(String),
}

pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "m4a", "m4b", "aac", "ogg", "opus", "wav", "wma", "aiff", "aif", "alac", "ape", "mka", "ac3", "eac3", "dts"];
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "avif", "gif", "tif", "tiff", "bmp", "heic", "heif", "jxl"];
const BOOK_EXTENSIONS: &[&str] = &["epub", "mobi", "azw", "azw3", "fb2", "pdf", "cbz", "cbr", "cb7"];

/// What a library's flow is for: its start box says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Takes {
    Videos,
    Sound,
    Pictures,
    Books,
    Folders,
    /// Web addresses aren't found in a folder.
    Nothing,
}

impl Takes {
    pub fn wants(self, p: &Path) -> bool {
        let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        match self {
            Takes::Videos => crate::names::is_convertible(p),
            Takes::Sound => AUDIO_EXTENSIONS.contains(&e.as_str()),
            Takes::Pictures => IMAGE_EXTENSIONS.contains(&e.as_str()),
            Takes::Books => BOOK_EXTENSIONS.contains(&e.as_str()),
            Takes::Folders | Takes::Nothing => false,
        }
    }
}

pub async fn takes(db: &sqlx::SqlitePool, flow: Option<i64>) -> Takes {
    let all = super::load_flows(db).await.unwrap_or_default();
    let Some(f) = all.iter().find(|f| Some(f.id) == flow) else { return Takes::Videos };
    let g = f.graph();
    match g.nodes.iter().map(|n| &n.kind).find(|k| k.is_start()) {
        Some(super::flows::Kind::More(m)) => match m.kind.as_str() {
            "audio_file" => Takes::Sound,
            "image_file" => Takes::Pictures,
            "book_input" => Takes::Books,
            "input_folder" => Takes::Folders,
            "input_url" => Takes::Nothing,
            _ => Takes::Videos,
        },
        _ => Takes::Videos,
    }
}

/// The folders straight inside a library, once nothing in them has changed
/// for a while.
pub(super) fn folders(root: &Path, settle: std::time::Duration) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.starts_with('.') || n == "recycle-bin" || n == "@eadir" || super::unpacking(&n) || !e.path().is_dir() {
            continue;
        }
        let new = walkdir::WalkDir::new(e.path()).into_iter().flatten().any(|f| f.metadata().ok().and_then(|m| m.modified().ok()).is_some_and(|m| m.elapsed().unwrap_or_default() < settle));
        if new {
            super::library_changed();
        } else if let Ok(m) = e.metadata() {
            out.push((e.path().to_string_lossy().to_string(), super::stamp_of(&m)));
        }
    }
    out
}

pub struct Spec {
    pub kind: String,
    group: usize,
    sign: String,
    name: [String; 2],
    outs: Outs,
    /// Programs and services it can't do without.
    pub needs: Vec<String>,
    about: [String; 2],
    /// The settings it has, with what they are from the start.
    set: Vec<(String, String)>,
}

impl Spec {
    pub fn group_name(&self) -> &'static str {
        CATALOG.groups[self.group][0].as_str()
    }
}

struct Field {
    /// text, area, code, secret, number, list, bool, flow or select
    how: String,
    options: Vec<[String; 3]>,
    label: [String; 2],
}

struct Catalog {
    fields: HashMap<String, Field>,
    groups: Vec<[String; 4]>,
    boxes: Vec<Spec>,
    /// Lunarwave's own boxes that do what one in FileFlows does.
    same: Vec<[String; 2]>,
}

fn pair(a: &str, b: &str) -> [String; 2] {
    [a.to_string(), b.to_string()]
}

/// "Yes~Ja" or a word that is the same in both.
fn both(t: &str) -> [String; 2] {
    let (en, sv) = t.split_once('~').unwrap_or((t, t));
    pair(en, sv)
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let mut c = Catalog { fields: HashMap::new(), groups: Vec::new(), boxes: Vec::new(), same: Vec::new() };
    let mut shared: HashMap<&str, &str> = HashMap::new();
    for l in include_str!("catalog.txt").lines().filter(|l| !l.is_empty() && !l.starts_with("//")) {
        let p: Vec<&str> = l.split('|').collect();
        match l.as_bytes()[0] {
            b'@' => {
                let (how, options) = match p[1].strip_prefix("select:") {
                    None => (p[1], Vec::new()),
                    Some(o) => (
                        "select",
                        o.split(',')
                            .map(|o| {
                                let (v, t) = o.split_once('=').expect("value=text");
                                let [en, sv] = both(t);
                                [v.to_string(), en, sv]
                            })
                            .collect(),
                    ),
                };
                c.fields.insert(p[0][1..].into(), Field { how: how.into(), options, label: pair(p[2], p[3]) });
            }
            b'%' => {
                shared.insert(p[0], p[1]);
            }
            // "#" is also the sign of a box: groups have four parts.
            b'#' => c.groups.push([p[0][1..].into(), p[1].into(), p[2].into(), p[3].into()]),
            b'=' => c.same.push(pair(&p[0][1..], p[1])),
            _ => {
                let outs = match p[4] {
                    "0" => Outs::Named(Vec::new()),
                    "1" => Outs::Named(vec![pair("", "")]),
                    "yn" => Outs::Named(vec![pair("yes", "ja"), pair("no", "nej")]),
                    "cn" => Outs::Named(vec![pair("changed", "ändrat"), pair("no change", "oförändrat")]),
                    "fn" => Outs::Named(vec![pair("found", "hittad"), pair("not found", "saknas")]),
                    o => match o.split_once(':') {
                        Some(("n", s)) => Outs::Count(s.into()),
                        Some((_, s)) => Outs::Lines(s.into()),
                        None => Outs::Named(o.split('/').map(both).collect()),
                    },
                };
                let set = p[8]
                    .split(';')
                    .filter(|s| !s.is_empty())
                    .flat_map(|s| if s == "%match" { shared[s].split(';').collect() } else { vec![s] })
                    .map(|s| s.split_once('=').map_or((s.to_string(), String::new()), |(k, v)| (k.into(), v.into())))
                    .collect();
                c.boxes.push(Spec {
                    kind: p[0].into(),
                    group: c.groups.len() - 1,
                    sign: p[1].into(),
                    name: pair(p[2], p[3]),
                    outs,
                    needs: p[5].split(',').filter(|n| !n.is_empty()).map(String::from).collect(),
                    about: pair(p[6], p[7]),
                    set,
                });
            }
        }
    }
    c
});

static BY_KIND: LazyLock<HashMap<&'static str, &'static Spec>> = LazyLock::new(|| CATALOG.boxes.iter().map(|b| (b.kind.as_str(), b)).collect());

pub fn spec(kind: &str) -> Option<&'static Spec> {
    BY_KIND.get(kind).copied()
}

/// What a setting is from the start, in the shape the editor saves it.
fn start_value(how: &str, v: &str) -> Value {
    match how {
        "bool" => json!(v == "true"),
        "number" | "flow" => v.parse::<i64>().map_or(Value::Null, |n| json!(n)),
        "list" => json!(v.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>()),
        _ => json!(v),
    }
}

impl More {
    pub fn outputs(&self) -> usize {
        match spec(&self.kind).map(|s| &s.outs) {
            None => 0,
            Some(Outs::Named(o)) => o.len(),
            Some(Outs::Count(s)) => self.set.get(s).and_then(Value::as_u64).unwrap_or(2).clamp(1, 10) as usize,
            Some(Outs::Lines(s)) => text::lines(self.set.get(s).and_then(Value::as_str).unwrap_or_default()).len().min(20) + 1,
        }
    }
    pub fn is_start(&self) -> bool {
        matches!(self.kind.as_str(), "input_folder" | "input_url" | "video_file" | "audio_file" | "image_file" | "book_input")
    }
    /// What is wrong with it before the flow is saved.
    pub fn check(&self) -> Result<(), String> {
        let Some(s) = spec(&self.kind) else { return Err(self.kind.clone()) };
        for (k, _) in &s.set {
            let v = self.set.get(k).and_then(Value::as_str).unwrap_or_default();
            let expression = match k.as_str() {
                "pattern" if self.kind == "pattern_match" => v,
                _ => v.strip_prefix('/').and_then(|v| v.strip_suffix('/')).unwrap_or_default(),
            };
            if !expression.contains('{') && regex::Regex::new(expression).is_err() {
                return Err(expression.to_string());
            }
        }
        Ok(())
    }
}

/// Takes passwords and keys out of a flow, and what may have one in it.
pub fn hide_secrets(f: &mut super::flows::Flow) {
    for n in &mut f.graph.nodes {
        let super::flows::Kind::More(m) = &mut n.kind else { continue };
        for (k, v) in &mut m.set {
            let secret = CATALOG.fields.get(k).is_none_or(|x| matches!(x.how.as_str(), "secret" | "code"));
            let may = matches!(k.as_str(), "url" | "headers" | "body" | "arguments" | "command" | "smtp" | "server");
            if (secret || may) && v.as_str().is_some_and(|t| !t.is_empty()) {
                *v = json!("(hidden)");
            }
        }
    }
}

/// Whether a program is on the server. Looked up once.
fn installed(program: &str) -> bool {
    static SEEN: LazyLock<std::sync::Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);
    if let Some(b) = SEEN.lock().unwrap().get(program) {
        return *b;
    }
    let there = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()));
    SEEN.lock().unwrap().insert(program.into(), there);
    there
}

/// Boxes that run commands of somebody's own choosing work only when the
/// container says so: an Admin's stolen sign-in isn't enough.
pub fn scripts_allowed() -> bool {
    crate::config::own("SCRIPTS").is_some_and(|v| matches!(v.trim(), "1" | "true" | "on" | "yes"))
}

/// What of a box's needs this server doesn't have.
pub fn missing(c: &crate::Config, s: &Spec) -> Option<String> {
    s.needs
        .iter()
        .find(|n| {
            !match n.as_str() {
                "scripts" => scripts_allowed(),
                "speech" => super::listen::installed().is_some(),
                "docker" => std::path::Path::new(script::DOCKER).exists(),
                "radarr" => c.radarr.is_some(),
                "sonarr" => c.sonarr.is_some(),
                p => installed(p),
            }
        })
        .cloned()
}

/// Everything the flow editor needs to draw the boxes, both languages.
pub fn for_the_editor(c: &crate::Config) -> Value {
    let cat = &*CATALOG;
    json!({
        "groups": cat.groups.iter().map(|g| json!({"id": g[0], "name": [g[1], g[2]], "colour": g[3]})).collect::<Vec<_>>(),
        "same": cat.same,
        "boxes": cat.boxes.iter().map(|b| json!({
            "type": b.kind,
            "group": cat.groups[b.group][0],
            "sign": b.sign,
            "name": b.name,
            "about": b.about,
            "outs": match &b.outs { Outs::Named(o) => json!(o), Outs::Count(s) => json!({"count": s}), Outs::Lines(s) => json!({"lines": s}) },
            "missing": missing(c, b),
            "fields": b.set.iter().map(|(k, v)| {
                let f = &cat.fields[k];
                json!({"key": k, "how": f.how, "options": f.options, "label": f.label, "start": start_value(&f.how, v)})
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}
