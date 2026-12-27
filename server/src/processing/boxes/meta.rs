//! Boxes that look films and shows up, and boxes that talk to Radarr, Sonarr
//! and other media servers.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use serde_json::{Value, json};

use super::build::model;
use super::files::{Go, Set, name_of};
use super::{text, web};
use crate::names;

/// The names to look a film or show up by, the likeliest first.
fn film_name(b: &Set<'_, '_>) -> names::ParsedName {
    let stem = b.r.orig.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let folder = b.r.orig.parent().map(name_of).unwrap_or_default();
    let (a, z) = (names::parse(&folder), names::parse(&stem));
    let library = b.r.job.library.as_ref().is_some_and(|l| Some(Path::new(&l.path)) == b.r.orig.parent());
    // A folder with a year is a film's own; "Downloads" isn't.
    if b.yes("use_folder") && !library && (a.year.is_some() || z.year.is_none() && a.title.len() > 2) { a } else { z }
}

fn show_name(b: &Set<'_, '_>) -> names::ParsedName {
    let up = |n: usize| b.r.orig.ancestors().nth(n).map(name_of).unwrap_or_default();
    let library = b.r.job.library.as_ref().map(|l| PathBuf::from(&l.path));
    let inside = |n: usize| library.as_deref() != b.r.orig.ancestors().nth(n);
    let stem = b.r.orig.file_stem().unwrap_or_default().to_string_lossy().to_string();
    // What stands before S01E02 in the name.
    let cut = regex::Regex::new(r"(?i)[ ._-]+(s\d{1,3}[ ._-]?e\d|\d{1,2}x\d{2,3}|s\d{1,3}\b|season\b)").expect("a pattern");
    let before = |t: &str| names::parse(cut.find(t).map_or(t, |m| &t[..m.start()]));
    if b.yes("use_folder") {
        if names::season_number(&up(1)).is_some() && inside(2) {
            return before(&up(2));
        }
        if inside(1) && (names::episode_numbers(&stem, None).is_none() || cut.find(&stem).is_none_or(|m| m.start() == 0)) {
            return before(&up(1));
        }
    }
    before(&stem)
}

fn episode_of(b: &Set<'_, '_>) -> Option<(i32, i32)> {
    let stem = b.r.orig.file_stem()?.to_string_lossy().to_string();
    names::episode_numbers(&stem, b.r.orig.parent().map(name_of).as_deref())
}

fn genres(v: &Value) -> String {
    v["genres"].as_array().into_iter().flatten().filter_map(|g| g["name"].as_str().or(g.as_str())).collect::<Vec<_>>().join(", ")
}

/// Puts what TMDB says about a film or show under `pre`.
fn keep(b: &mut Set<'_, '_>, pre: &str, v: &Value) {
    let t = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let film = pre == "movie";
    let date = t(if film { "release_date" } else { "first_air_date" });
    let set = [
        ("Title", t(if film { "title" } else { "name" })),
        ("OriginalTitle", t(if film { "original_title" } else { "original_name" })),
        ("Year", date.get(..4).unwrap_or_default().to_string()),
        ("Overview", t("overview")),
        ("Genres", genres(v)),
        ("Rating", v["vote_average"].as_f64().map(|n| format!("{n:.1}")).unwrap_or_default()),
        ("TmdbId", v["id"].as_i64().unwrap_or(0).to_string()),
        ("ImdbId", v["external_ids"]["imdb_id"].as_str().or(v["imdb_id"].as_str()).unwrap_or_default().to_string()),
        ("TvdbId", v["external_ids"]["tvdb_id"].as_i64().map(|n| n.to_string()).unwrap_or_default()),
        ("Keywords", v["keywords"][if film { "keywords" } else { "results" }].as_array().into_iter().flatten().filter_map(|k| k["name"].as_str()).collect::<Vec<_>>().join(", ")),
        ("OriginalLanguage", text::code3(&t("original_language"))),
    ];
    for (k, x) in set {
        b.r.vars.set(&format!("{pre}.{k}"), x);
    }
    let l = text::code3(&t("original_language"));
    b.r.vars.set("OriginalLanguage", l);
    let line = format!("Found {} ({})", b.r.vars.get(&format!("{pre}.Title")).unwrap_or_default(), date.get(..4).unwrap_or("?"));
    b.r.log.line(line);
}

async fn movie(b: &mut Set<'_, '_>) -> anyhow::Result<bool> {
    let t = b.r.s.tmdb.as_ref().context("TMDB isn't set up")?;
    let n = film_name(b);
    let id = match (n.tmdb_id, &n.imdb_id) {
        (Some(id), _) => Some(id),
        (None, Some(i)) => t.find_imdb(i, "movie").await?,
        _ => None,
    };
    let id = match id {
        Some(id) => Some(id),
        None => t.find_movie(&n.title, n.year).await?,
    };
    let Some(id) = id else {
        b.r.log.line(format!("TMDB doesn't know {}", n.title));
        return Ok(false);
    };
    let v = t.json(&format!("movie/{id}?append_to_response=keywords,external_ids")).await?;
    keep(b, "movie", &v);
    Ok(true)
}

async fn show(b: &mut Set<'_, '_>) -> anyhow::Result<Option<i64>> {
    let t = b.r.s.tmdb.as_ref().context("TMDB isn't set up")?;
    let n = show_name(b);
    let id = match (n.tmdb_id, &n.imdb_id) {
        (Some(id), _) => Some(id),
        (None, Some(i)) => t.find_imdb(i, "tv").await?,
        _ => t.find_show(&n.title, n.year).await?,
    };
    let Some(id) = id else {
        b.r.log.line(format!("TMDB doesn't know {}", n.title));
        return Ok(None);
    };
    let v = t.json(&format!("tv/{id}?append_to_response=keywords,external_ids")).await?;
    keep(b, "tvshow", &v);
    Ok(Some(id))
}

async fn episode(b: &mut Set<'_, '_>) -> anyhow::Result<bool> {
    let Some((season, n)) = episode_of(b) else {
        b.r.log.line("There is no season and episode in the name.");
        return Ok(false);
    };
    let Some(id) = show(b).await? else { return Ok(false) };
    let t = b.r.s.tmdb.as_ref().context("TMDB isn't set up")?;
    // A season TMDB doesn't have is the same as an episode it doesn't have.
    let list = t.season(id, season).await.map(|s| s.episodes).unwrap_or_default();
    let Some(e) = list.into_iter().find(|e| e.episode_number == n) else { return Ok(false) };
    for k in ["Title", "Year", "Genres", "TmdbId", "ImdbId", "TvdbId"] {
        let v = b.r.vars.get(&format!("tvshow.{k}")).unwrap_or_default().to_string();
        b.r.vars.set(&format!("tvepisode.{k}"), v);
    }
    b.r.vars.set("tvepisode.Season", season);
    b.r.vars.set("tvepisode.Episode", n);
    b.r.vars.set("tvepisode.Subtitle", e.name.unwrap_or_default());
    b.r.vars.set("tvepisode.Overview", e.overview.unwrap_or_default());
    b.r.vars.set("tvepisode.AirDate", e.air_date.unwrap_or_default());
    Ok(true)
}

async fn anime(b: &mut Set<'_, '_>) -> anyhow::Result<bool> {
    let n = show_name(b);
    let q = "query($s:String){Page(perPage:1){media(search:$s,type:ANIME){id title{romaji english native} startDate{year} genres countryOfOrigin description(asHtml:false) averageScore}}}";
    let v: Value = web::sent(web::client(30)?.post("https://graphql.anilist.co").json(&json!({"query": q, "variables": {"s": n.title}})), "AniList").await?.json().await?;
    let m = &v["data"]["Page"]["media"][0];
    if m.is_null() {
        return Ok(false);
    }
    let t = |k: &str| m["title"][k].as_str().unwrap_or_default().to_string();
    let title = Some(t("english")).filter(|x| !x.is_empty()).unwrap_or(t("romaji"));
    let l = match m["countryOfOrigin"].as_str() {
        Some("KR") => "kor",
        Some("CN" | "TW") => "zho",
        _ => "jpn",
    };
    for (k, x) in [
        ("Title", title),
        ("OriginalTitle", t("native")),
        ("RomajiTitle", t("romaji")),
        ("Year", m["startDate"]["year"].as_i64().map(|y| y.to_string()).unwrap_or_default()),
        ("Genres", genres(m)),
        ("Overview", m["description"].as_str().unwrap_or_default().to_string()),
        ("AniListId", m["id"].as_i64().unwrap_or(0).to_string()),
        ("OriginalLanguage", l.to_string()),
    ] {
        b.r.vars.set(&format!("tvshow.{k}"), x);
    }
    b.r.vars.set("OriginalLanguage", l);
    Ok(true)
}

// ---------- intro and credits ----------

struct Part {
    kind: &'static str,
    from: f64,
    to: f64,
}

struct Ids {
    imdb: String,
    tmdb: String,
    episode: Option<(i32, i32)>,
}

/// The film's or show's numbers, looked up if no box has done that.
async fn ids(b: &mut Set<'_, '_>) -> anyhow::Result<Option<Ids>> {
    let episode = episode_of(b);
    let pre = if episode.is_some() { "tvshow" } else { "movie" };
    let known = |b: &Set<'_, '_>| b.r.vars.get(&format!("{pre}.TmdbId")).is_some_and(|i| !i.is_empty() && i != "0");
    if !known(b) {
        let found = if episode.is_some() { show(b).await?.is_some() } else { movie(b).await? };
        if !found {
            return Ok(None);
        }
    }
    let get = |k: &str| b.r.vars.get(&format!("{pre}.{k}")).unwrap_or_default().to_string();
    Ok(Some(Ids { imdb: get("ImdbId"), tmdb: get("TmdbId"), episode }))
}

async fn asked(q: reqwest::RequestBuilder, who: &str) -> anyhow::Result<Option<Value>> {
    let res = q.send().await.map_err(|e| e.without_url()).with_context(|| format!("could not reach {who}"))?;
    if res.status().as_u16() == 404 {
        return Ok(None);
    }
    ensure!(res.status().is_success(), "{who} answered {}", res.status());
    Ok(Some(serde_json::from_slice(&web::body(res, 1 << 20).await?)?))
}

async fn introdb(i: &Ids, long: f64) -> anyhow::Result<Vec<Part>> {
    if i.imdb.is_empty() {
        return Ok(Vec::new());
    }
    let mut q = web::client(30)?.get("https://api.introdb.app/segments").query(&[("imdb_id", &i.imdb)]);
    q = match i.episode {
        Some((s, e)) => q.query(&[("season", s), ("episode", e)]),
        None => q.query(&[("is_movie", "true")]),
    };
    let Some(v) = asked(q, "IntroDB.app").await? else { return Ok(Vec::new()) };
    Ok([("intro", "Intro"), ("recap", "Recap"), ("outro", "Credits"), ("post_credits", "After the credits")]
        .into_iter()
        .filter(|(k, _)| v[k].is_object())
        .map(|(k, kind)| Part { kind, from: v[k]["start_sec"].as_f64().unwrap_or(0.0), to: v[k]["end_sec"].as_f64().unwrap_or(long) })
        .collect())
}

async fn theintrodb(i: &Ids, key: &str, long: f64) -> anyhow::Result<Vec<Part>> {
    let mut q = web::client(30)?.get("https://api.theintrodb.org/v4/media").query(&[("tmdb_id", i.tmdb.as_str()), ("duration_ms", &format!("{}", (long * 1000.0) as u64))]);
    if let Some((s, e)) = i.episode {
        q = q.query(&[("season", s), ("episode", e)]);
    }
    if !key.is_empty() {
        q = q.bearer_auth(key);
    }
    let Some(v) = asked(q, "TheIntroDB.org").await? else { return Ok(Vec::new()) };
    Ok([("intro", "Intro"), ("recap", "Recap"), ("credits", "Credits"), ("preview", "Preview")]
        .into_iter()
        .filter_map(|(k, kind)| {
            let p = v[k].as_array()?.first()?;
            Some(Part { kind, from: p["start_ms"].as_f64().unwrap_or(0.0) / 1000.0, to: p["end_ms"].as_f64().map_or(long, |n| n / 1000.0) })
        })
        .collect())
}

/// What Lunarwave has heard itself, by comparing a season's episodes.
async fn own_parts(b: &Set<'_, '_>, long: f64) -> anyhow::Result<Vec<Part>> {
    let r: Option<(Option<f64>, Option<f64>, Option<f64>)> =
        sqlx::query_as("SELECT m.intro_start, m.intro_end, m.credits_start FROM episode_markers m JOIN episodes e ON e.id = m.episode_id WHERE e.path = ?").bind(&b.r.job.path).fetch_optional(&b.r.s.db).await?;
    let Some((from, to, credits)) = r else { return Ok(Vec::new()) };
    let mut p = Vec::new();
    if let (Some(from), Some(to)) = (from, to) {
        p.push(Part { kind: "Intro", from, to });
    }
    if let Some(from) = credits {
        p.push(Part { kind: "Credits", from, to: long });
    }
    Ok(p)
}

/// Where the end credits begin, if anybody knows.
pub(super) async fn known_credits(b: &mut Set<'_, '_>) -> anyhow::Result<Option<f64>> {
    let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
    if let Some(p) = own_parts(b, long).await?.into_iter().find(|p| p.kind == "Credits") {
        return Ok(Some(p.from));
    }
    let named = |t: &str| {
        let t = t.to_lowercase();
        ["credits", "end credits", "closing credits", "outro", "eftertexter"].iter().any(|n| t == *n)
    };
    if let Some(c) = b.r.model.as_ref().and_then(|m| m.chapters.as_ref()).and_then(|c| c.iter().find(|c| named(&c.2))) {
        return Ok(Some(c.0));
    }
    Ok(b.r.probe.as_ref().and_then(|p| p.chapters.iter().find(|c| named(c.title())).map(|c| c.start())))
}

/// Puts named parts among the chapters that are there.
fn with_parts(old: Vec<(f64, f64, String)>, mut parts: Vec<Part>, long: f64) -> Vec<(f64, f64, String)> {
    parts.retain_mut(|p| {
        (p.from, p.to) = (p.from.max(0.0), p.to.min(long));
        p.to - p.from > 1.0
    });
    parts.sort_by(|a, b| a.from.total_cmp(&b.from));
    let whole = old.is_empty();
    let mut out = Vec::new();
    for (a, z, name) in if whole { vec![(0.0, long, String::new())] } else { old } {
        let mut at = a;
        for p in &parts {
            if p.to <= at || p.from >= z {
                continue;
            }
            if p.from - at > 1.0 {
                out.push((at, p.from, name.clone()));
            }
            at = p.to;
        }
        if z - at > 1.0 {
            out.push((at, z, name));
        }
    }
    let mut n = 0;
    if whole {
        for c in &mut out {
            n += 1;
            c.2 = format!("Chapter {n}");
        }
    }
    let mut last = 0.0;
    for p in parts {
        // Two that say the same time: the first one counts.
        if p.from + 1.0 >= last {
            last = p.to;
            out.push((p.from, p.to, p.kind.to_string()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

async fn put_parts(b: &mut Set<'_, '_>, parts: Vec<Part>, long: f64) -> anyhow::Result<Go> {
    let on = |k: &str| match k {
        "Intro" => b.yes("s_intro"),
        "Recap" => b.yes("s_recap"),
        "Credits" => b.yes("s_credits"),
        "Preview" => b.yes("s_preview"),
        _ => b.yes("s_post"),
    };
    let parts: Vec<Part> = parts.into_iter().filter(|p| on(p.kind) && p.from < long).collect();
    if parts.is_empty() {
        return Ok(Go::Out(1));
    }
    let what = parts.iter().map(|p| format!("{} at {}", p.kind, super::build::clock(p.from))).collect::<Vec<_>>().join(", ");
    let have = b.r.probe.as_ref().map(|p| p.chapters.iter().map(|c| (c.start(), c.end(), c.title().to_string())).collect::<Vec<_>>()).unwrap_or_default();
    let m = model(b.r)?;
    let old = m.chapters.take().unwrap_or(have);
    m.chapters = Some(with_parts(old, parts, long));
    b.did(format!("chapters: {what}"))
}

// ---------- names ----------

/// Where a name with folders in it leads. Each part is filled in by itself,
/// so a title with a slash doesn't become a folder.
fn placed(b: &Set<'_, '_>, k: &str) -> anyhow::Result<PathBuf> {
    let home = match b.text("folder").as_str() {
        "" => b.r.job.library.as_ref().map(|l| PathBuf::from(&l.path)).or(b.r.orig.parent().map(PathBuf::from)).context("the box has no folder filled in")?,
        _ => b.path("folder")?,
    };
    let mut to = home;
    for p in b.raw(k).split('/') {
        // A name of its own that is empty ("Show - S01E02 - .mkv") goes too.
        let p = text::file_name(&b.r.vars.fill(p)).replace(" - .", ".").replace(" ()", "");
        ensure!(!p.contains('{'), "{p}: a variable in it isn't known");
        if !p.is_empty() {
            to.push(p);
        }
    }
    ensure!(to.extension() == b.r.work.extension(), "the name has to end with {{ext}}");
    Ok(to)
}

fn xml(b: &Set<'_, '_>) -> Option<String> {
    let v = |k: &str| b.r.vars.get(k).filter(|v| !v.is_empty() && *v != "0").map(text::escape_xml);
    let tag = |t: &str, k: &str| v(k).map(|x| format!("  <{t}>{x}</{t}>\n")).unwrap_or_default();
    let id = |t: &str, k: &str| v(k).map(|x| format!("  <uniqueid type=\"{t}\"{}>{x}</uniqueid>\n", if t == "tmdb" { " default=\"true\"" } else { "" })).unwrap_or_default();
    let list = |pre: &str| v(&format!("{pre}.Genres")).unwrap_or_default().split(", ").filter(|g| !g.is_empty()).map(|g| format!("  <genre>{g}</genre>\n")).collect::<String>();
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    if v("tvepisode.Title").is_some() {
        return Some(format!(
            "{head}<episodedetails>\n{}{}{}{}{}{}</episodedetails>\n",
            tag("title", "tvepisode.Subtitle"),
            tag("showtitle", "tvepisode.Title"),
            tag("season", "tvepisode.Season"),
            tag("episode", "tvepisode.Episode"),
            tag("plot", "tvepisode.Overview"),
            tag("aired", "tvepisode.AirDate")
        ));
    }
    let (root, pre) = if v("movie.Title").is_some() { ("movie", "movie") } else { ("tvshow", "tvshow") };
    v(&format!("{pre}.Title"))?;
    let k = |x: &str| format!("{pre}.{x}");
    Some(format!(
        "{head}<{root}>\n{}{}{}{}{}{}{}{}</{root}>\n",
        tag("title", &k("Title")),
        tag("originaltitle", &k("OriginalTitle")),
        tag("year", &k("Year")),
        tag("plot", &k("Overview")),
        tag("rating", &k("Rating")),
        id("tmdb", &k("TmdbId")),
        id("imdb", &k("ImdbId")),
        list(pre)
    ))
}

// ---------- media servers ----------

/// Plex's libraries: number and folders.
async fn sections(b: &Set<'_, '_>) -> anyhow::Result<(reqwest::Client, String, String, Vec<(String, Vec<String>)>)> {
    let (http, s, token) = (web::client(120)?, web::server(b, "server")?, b.text("token"));
    let v: Value = web::sent(http.get(format!("{s}/library/sections")).header("X-Plex-Token", &token).header("Accept", "application/json"), "Plex").await?.json().await?;
    let want = b.text("section");
    let list = v["MediaContainer"]["Directory"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| Some((d["key"].as_str()?.to_string(), d["Location"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str().map(String::from)).collect())))
        .filter(|(k, _)| want.is_empty() || want == *k)
        .collect();
    Ok((http, s, token, list))
}

/// The file as another server sees it, when it has the folder elsewhere.
fn there(b: &Set<'_, '_>) -> PathBuf {
    let f = b.r.placed.clone().unwrap_or_else(|| b.r.work.clone());
    match b.text("path_there") {
        p if p.is_empty() => f,
        p => Path::new(&p).join(name_of(&f)),
    }
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let kind = b.m.kind.clone();
    let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
    match kind.as_str() {
        "movie_lookup" => {
            let f = movie(b).await?;
            return b.yn(f);
        }
        "tv_show_lookup" => {
            let f = show(b).await?.is_some();
            return b.yn(f);
        }
        "tv_episode_lookup" => {
            let f = episode(b).await?;
            return b.yn(f);
        }
        "anime_show_lookup" => {
            let f = anime(b).await?;
            return b.yn(f);
        }
        "genre_matches" | "movie_keyword_matches" => {
            let (keys, set): (&[&str], _) = if kind == "genre_matches" { (&["movie.Genres", "tvshow.Genres"], "genres") } else { (&["movie.Keywords", "tvshow.Keywords"], "keywords") };
            let have = keys.iter().filter_map(|k| b.r.vars.get(k)).collect::<Vec<_>>().join(", ");
            let want = b.list(set);
            return b.yn(have.split(", ").any(|h| !h.is_empty() && want.iter().any(|w| text::matches(h, w))));
        }
        "introdb_chapters" => {
            let Some(i) = ids(b).await? else { return Ok(Go::Out(1)) };
            return put_parts(b, introdb(&i, long).await?, long).await;
        }
        "theintrodb_chapters" => {
            let Some(i) = ids(b).await? else { return Ok(Go::Out(1)) };
            return put_parts(b, theintrodb(&i, &b.text("api_key"), long).await?, long).await;
        }
        "media_segment_detector" => {
            let mut parts = own_parts(b, long).await?;
            if let Some(i) = ids(b).await.unwrap_or_default() {
                // One that doesn't answer leaves it to the others.
                for more in [theintrodb(&i, "", long).await, introdb(&i, long).await] {
                    match more {
                        Ok(m) => m.into_iter().for_each(|p| {
                            if !parts.iter().any(|h| h.kind == p.kind) {
                                parts.push(p);
                            }
                        }),
                        Err(e) => b.r.log.line(format!("{e:#}")),
                    }
                }
            }
            return put_parts(b, parts, long).await;
        }
        "music_meta" => {
            let p = b.r.probe.clone().context("this isn't a sound file")?;
            let t = super::audio::tags(&p);
            for (k, tag) in [("Artist", "artist"), ("AlbumArtist", "album_artist"), ("Album", "album"), ("Title", "title"), ("Genre", "genre"), ("Track", "track"), ("Disc", "disc")] {
                let v = t.get(tag).cloned().unwrap_or_default();
                // "3/12" is the third.
                let v = if matches!(k, "Track" | "Disc") { v.split('/').next().unwrap_or_default().to_string() } else { v };
                b.r.vars.set(&format!("music.{k}"), v);
            }
            let y = t.get("date").or(t.get("year")).and_then(|d| d.get(..4)).unwrap_or_default().to_string();
            b.r.vars.set("music.Year", y);
        }
        "nfo_file_creator" => {
            let Some(x) = xml(b) else { return Ok(Go::Out(1)) };
            let to = super::audio::own_file(b, "output_file", "nfo")?;
            if b.r.would(format!("write {}", name_of(&to))) {
                return next;
            }
            let half = b.r.fresh_named("info.nfo").await?;
            tokio::fs::write(&half, x).await?;
            b.r.save_beside(&half, &to).await?;
        }
        "rename_movie" | "rename_episode" => {
            let (have, set) = if kind == "rename_movie" { ("movie.Title", "movie_pattern") } else { ("tvepisode.Title", "episode_pattern") };
            if b.r.vars.get(have).is_none_or(str::is_empty) {
                return Ok(Go::Out(1));
            }
            let to = placed(b, set)?;
            if to != b.r.work {
                b.move_to(to, true).await?;
            }
        }
        "emby_updater" | "jellyfin_updater" => {
            let (s, token) = (web::server(b, "server")?, b.text("token"));
            let name = if kind.starts_with("emby") { "Emby" } else { "Jellyfin" };
            if b.r.would(format!("tell {name} to look for new files")) {
                return next;
            }
            ensure!(token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "that isn't an API key");
            web::sent(web::client(60)?.post(format!("{s}/Library/Refresh")).header("X-Emby-Token", &token).header("Authorization", format!("MediaBrowser Token=\"{token}\"")).header("content-length", 0), name).await?;
        }
        "plex_updater" => {
            let (http, s, token, list) = sections(b).await?;
            let d = there(b).parent().map(|p| p.display().to_string()).unwrap_or_default();
            if b.r.would("tell Plex to look for new files".into()) {
                return next;
            }
            // Only the folder, in the library that has it; else all of it.
            let with: Vec<_> = list.iter().filter(|(_, l)| l.iter().any(|l| Path::new(&d).starts_with(l))).collect();
            let found = !with.is_empty();
            for (k, _) in if found { with } else { list.iter().collect() } {
                let mut q = http.get(format!("{s}/library/sections/{k}/refresh")).header("X-Plex-Token", &token);
                if found {
                    q = q.query(&[("path", &d)]);
                }
                web::sent(q, "Plex").await?;
            }
        }
        "plex_analyze" => {
            let (http, s, token, list) = sections(b).await?;
            let f = there(b).display().to_string();
            if b.r.would("tell Plex to look closer at the film".into()) {
                return next;
            }
            for (k, folders) in &list {
                if !folders.iter().any(|l| Path::new(&f).starts_with(l)) {
                    continue;
                }
                for sort in ["1", "4"] {
                    let v: Value = web::sent(http.get(format!("{s}/library/sections/{k}/all")).query(&[("type", sort)]).header("X-Plex-Token", &token).header("Accept", "application/json"), "Plex").await?.json().await?;
                    let hit = v["MediaContainer"]["Metadata"].as_array().into_iter().flatten().find(|m| {
                        m["Media"].as_array().into_iter().flatten().flat_map(|x| x["Part"].as_array().into_iter().flatten()).any(|p| p["file"].as_str() == Some(&f))
                    });
                    if let Some(id) = hit.and_then(|m| m["ratingKey"].as_str()) {
                        web::sent(http.put(format!("{s}/library/metadata/{id}/analyze")).header("X-Plex-Token", &token).header("content-length", 0), "Plex").await?;
                        return next;
                    }
                }
            }
            bail!("Plex doesn't have {f}");
        }
        k if k.starts_with("radarr_") || k.starts_with("sonarr_") => {
            let films = k.starts_with("radarr");
            let c = if films { b.r.s.radarr.clone() } else { b.r.s.sonarr.clone() }.context("it isn't set up")?;
            if k.ends_with("manual_import") {
                let p = there(b).display().to_string();
                if !b.r.would(format!("import with {}", if films { "Radarr" } else { "Sonarr" })) {
                    c.import_path(films, &p).await?;
                }
                return next;
            }
            let Some(v) = c.by_path(films, &b.r.orig.to_string_lossy()).await? else { return Ok(Go::Out(1)) };
            let l = text::code3(v["originalLanguage"]["name"].as_str().unwrap_or_default());
            if k.ends_with("_original_language") {
                if l.is_empty() {
                    return Ok(Go::Out(1));
                }
                b.r.vars.set("OriginalLanguage", l);
                return next;
            }
            if k.ends_with("_refresh") {
                if !b.r.would(format!("{} looks at it again", if films { "Radarr" } else { "Sonarr" })) {
                    c.refresh(films, v["id"].as_i64().context("no id")?).await?;
                }
                return next;
            }
            let pre = if films { "movie" } else { "tvshow" };
            for (n, x) in [("Title", &v["title"]), ("Year", &v["year"]), ("TmdbId", &v["tmdbId"]), ("ImdbId", &v["imdbId"]), ("TvdbId", &v["tvdbId"]), ("Overview", &v["overview"]), ("OriginalTitle", &v["originalTitle"])] {
                if let Some(x) = x.as_str().map(String::from).or(x.as_i64().map(|n| n.to_string())) {
                    b.r.vars.set(&format!("{pre}.{n}"), x);
                }
            }
            b.r.vars.set(&format!("{pre}.Genres"), genres(&v));
            b.r.vars.set(&format!("{pre}.OriginalLanguage"), &l);
            b.r.vars.set("OriginalLanguage", l);
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_go_among_the_chapters() {
        let p = |kind, from, to| Part { kind, from, to };
        let got = with_parts(vec![], vec![p("Credits", 950.0, 5000.0), p("Intro", 30.0, 90.0)], 1000.0);
        assert_eq!(got, [(0.0, 30.0, "Chapter 1".into()), (30.0, 90.0, "Intro".into()), (90.0, 950.0, "Chapter 2".into()), (950.0, 1000.0, "Credits".into())]);
        let got = with_parts(vec![(0.0, 60.0, "A".into()), (60.0, 100.0, "B".into())], vec![p("Intro", 50.0, 70.0)], 100.0);
        assert_eq!(got, [(0.0, 50.0, "A".into()), (50.0, 70.0, "Intro".into()), (70.0, 100.0, "B".into())]);
    }
}
