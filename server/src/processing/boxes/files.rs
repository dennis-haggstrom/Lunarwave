//! Going through a flow box by box, and the boxes for files, folders and
//! variables. The original is never touched before a new file has been made
//! and checked; what is taken away goes to the recycle bin.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use serde_json::Value;

use super::super::flows::{self, Flow, Kind, Plan};
use super::super::probe::{self, Probe};
use super::super::{Job, Log, stamp};
use super::text::{self, Vars};
use super::{More, audio, build, checks, images, meta, script, subs, video, web};
use crate::AppState;

/// Where a flow goes from a box.
pub(super) enum Go {
    Out(usize),
    Done,
}

pub struct Run<'a> {
    pub(super) s: &'a AppState,
    pub(super) job: &'a Job,
    pub(super) all: &'a [Flow],
    pub(super) log: &'a mut Log,
    /// Only says what it would do ("Test on a file").
    pub(super) dry: bool,
    /// The file, folder or address the flow began with.
    pub(super) orig: PathBuf,
    orig_stamp: Option<String>,
    /// The file as it is now.
    pub(super) work: PathBuf,
    /// What ffprobe says about it. None: not a film or a sound file.
    pub(super) probe: Option<Probe>,
    pub(super) first: Option<Probe>,
    pub(super) vars: Vars,
    pub(super) model: Option<build::Model>,
    pub(super) sound: Option<audio::Builder>,
    pub(super) picture: Option<images::Builder>,
    /// Encoders switched off by Disable boxes.
    pub(super) no_gpu: HashSet<&'static str>,
    pub(super) device: String,
    dir: PathBuf,
    /// Half-made files elsewhere, taken away at the end.
    pub(super) temps: Vec<PathBuf>,
    /// Files whose contents are in the new film now: taken away once it is in
    /// its place.
    pub(super) used: Vec<PathBuf>,
    made: usize,
    /// A box has put the result where it should be.
    pub(super) placed: Option<PathBuf>,
    /// What happened, as a plan: the same words for the history and the test.
    pub(super) plan: Plan,
    /// Why the original should stay (quality.rs).
    pub(super) doubt: Option<String>,
    depth: usize,
}

/// Does this flow, or one it goes on to, have any box from the catalog?
pub fn wanted(start: &Flow, all: &[Flow]) -> bool {
    let (mut seen, mut todo) = (HashSet::new(), vec![start]);
    while let Some(f) = todo.pop() {
        if !seen.insert(f.id) {
            continue;
        }
        for n in &f.graph().nodes {
            match &n.kind {
                Kind::More(_) => return true,
                Kind::GotoFlow { flow } => todo.extend(all.iter().find(|f| f.id == *flow)),
                _ => {}
            }
        }
    }
    false
}

/// Runs the flow. `Ok` has what was done and where the result is.
pub async fn run(s: &AppState, job: &Job, all: &[Flow], start: &Flow, log: &mut Log, dry: bool) -> anyhow::Result<(Plan, PathBuf)> {
    let mut r = Run::new(s, job, all, log, dry, PathBuf::from(&job.path), 0).await;
    let done = r.go(start).await;
    r.clear().await;
    if let Err(e) = done {
        if !dry {
            return Err(e);
        }
        r.plan.failed = Some(format!("{e:#}"));
    }
    let at = r.placed.clone().unwrap_or_else(|| r.orig.clone());
    Ok((std::mem::take(&mut r.plan), at))
}

impl<'a> Run<'a> {
    async fn new(s: &'a AppState, job: &'a Job, all: &'a [Flow], log: &'a mut Log, dry: bool, orig: PathBuf, depth: usize) -> Run<'a> {
        let dir = match orig.parent().filter(|_| !is_url(&orig)) {
            Some(p) => p.join(format!(".lunarwave-{}-{}", job.id, crate::unique())),
            None => s.config.data_dir.join("work").join(crate::unique().to_string()),
        };
        let probe = if orig.is_file() { probe::probe(&orig.to_string_lossy()).await.ok() } else { None };
        let mut r = Run {
            orig_stamp: stamp(&orig).await,
            work: orig.clone(),
            first: probe.clone(),
            probe,
            orig,
            vars: Vars::default(),
            model: None,
            sound: None,
            picture: None,
            no_gpu: HashSet::new(),
            device: s.config.render_device.clone(),
            dir,
            temps: Vec::new(),
            used: Vec::new(),
            made: 0,
            placed: None,
            plan: Plan::default(),
            doubt: None,
            depth,
            s,
            job,
            all,
            log,
            dry,
        };
        r.refresh().await;
        r
    }

    /// Takes the half-made files away.
    async fn clear(&mut self) {
        for t in self.temps.drain(..) {
            let _ = tokio::fs::remove_file(t).await;
        }
        if !self.dry && self.dir.exists() {
            let _ = tokio::fs::remove_dir_all(&self.dir).await;
        }
    }

    pub(super) fn stopped(&self) -> anyhow::Result<()> {
        ensure!(!self.s.processing.stopping(self.job.id), "stopped by the Admin");
        Ok(())
    }

    async fn go(&mut self, start: &Flow) -> anyhow::Result<()> {
        // The commentary check's word on which track is the film.
        if let Some(p) = self.probe.as_mut().filter(|p| p.video().is_some() && !p.audio().is_empty()) {
            let mut notes = Vec::new();
            let guarded = super::super::audio_check::guard_main(p, &self.job.path, "eng", &mut notes).await;
            for n in notes {
                self.log.line(n);
            }
            if start.graph().nodes.iter().any(|n| matches!(n.kind, Kind::AudioOpus { .. } | Kind::AudioDolby { .. })) {
                guarded?;
            }
        }
        self.walk(start).await?;
        if self.plan.skipped.is_some() {
            return Ok(());
        }
        // The flow has ended: what is still waiting is made now, and takes the
        // original's place if no box has put it somewhere.
        build::finish(self).await?;
        audio::finish(self).await?;
        images::finish(self).await?;
        if self.placed.is_none() && self.work != self.orig && self.orig.is_file() && self.work.starts_with(&self.dir) {
            self.replace_original().await?;
        }
        if self.placed.is_some() && !self.dry {
            for p in std::mem::take(&mut self.used) {
                if p.is_file() {
                    self.away(&p).await?;
                }
            }
        }
        if self.placed.is_some() && !self.dry {
            let (from, to) = (self.job.path.clone(), self.placed.as_ref().unwrap_or(&self.orig).to_string_lossy().to_string());
            sqlx::query("UPDATE OR REPLACE file_properties SET path = ? WHERE path = ?").bind(to).bind(from).execute(&self.s.db).await?;
        }
        Ok(())
    }

    async fn walk(&mut self, start: &Flow) -> anyhow::Result<()> {
        let mut flow = start.clone();
        let mut hops = 0;
        let mut visits = 0;
        'flows: loop {
            self.plan.flows_used.push(flow.name.clone());
            let g = flow.graph().into_owned();
            let mut at = g.nodes.iter().find(|n| n.kind.is_start()).map(|n| n.id.clone());
            while let Some(id) = at {
                self.stopped()?;
                visits += 1;
                ensure!(visits <= 500, "the flow {} goes round in a loop", flow.name);
                let Some(n) = g.node(&id) else { break };
                self.plan.trail.push((flow.id, n.id.clone()));
                let path = self.work.to_string_lossy().to_string();
                let out = match &n.kind {
                    Kind::GotoFlow { flow: next } => {
                        hops += 1;
                        let next = self.all.iter().find(|f| f.id == *next).filter(|_| hops < 8);
                        let Some(f) = next else {
                            self.plan.skipped = Some("a Go to flow box points to a flow that is gone".into());
                            return Ok(());
                        };
                        flow = f.clone();
                        continue 'flows;
                    }
                    Kind::Skip { reason } => {
                        self.plan.skipped = Some(if reason.is_empty() { "skipped by the flow".into() } else { self.vars.fill(reason) });
                        return Ok(());
                    }
                    Kind::Fail { reason } => {
                        let why = if reason.is_empty() { "the flow says this file fails".into() } else { self.vars.fill(reason) };
                        bail!("{why}");
                    }
                    Kind::ArrImport {} => {
                        self.plan.arr_import = true;
                        0
                    }
                    Kind::More(m) => {
                        let name = if n.label.is_empty() { super::spec(&m.kind).map_or("?", |s| s.name[0].as_str()) } else { &n.label };
                        self.log.line(format!("Box: {name}"));
                        let mut b = Set { m, r: self };
                        match b.run().await.with_context(|| name.to_string())? {
                            Go::Done => break 'flows,
                            Go::Out(o) => o,
                        }
                    }
                    kind => match self.probe.as_ref().and_then(|p| flows::answer(kind, p, &path)) {
                        Some(o) => o,
                        None if kind.outputs() > 1 => kind.outputs() - 1,
                        None => {
                            build::own_box(self, kind)?;
                            0
                        }
                    },
                };
                at = n.next.get(out).cloned().flatten();
            }
            break;
        }
        Ok(())
    }

    // ---------- the working file ----------

    /// A new place for a half-made file: a folder of its own, so the name stays.
    pub(super) async fn fresh(&mut self, ext: &str) -> anyhow::Result<PathBuf> {
        let stem = self.work.file_stem().unwrap_or_default().to_string_lossy().to_string();
        self.fresh_named(&if ext.is_empty() { stem } else { format!("{stem}.{ext}") }).await
    }
    pub(super) async fn fresh_named(&mut self, name: &str) -> anyhow::Result<PathBuf> {
        self.made += 1;
        let d = self.dir.join(self.made.to_string());
        if !self.dry {
            tokio::fs::create_dir_all(&d).await.context("could not make a folder to work in")?;
        }
        Ok(d.join(name))
    }

    /// Goes on with this file.
    pub(super) async fn set_work(&mut self, p: PathBuf) {
        let old = std::mem::replace(&mut self.work, p);
        // Half-made files aren't kept longer than they are needed.
        if old != self.work && old.starts_with(&self.dir) && !self.dry {
            let _ = tokio::fs::remove_file(old).await;
        }
        self.reread().await;
    }

    pub(super) async fn reread(&mut self) {
        self.probe = if self.work.is_file() { probe::probe(&self.work.to_string_lossy()).await.ok() } else { None };
        self.model = None;
        self.refresh().await;
    }

    /// Puts what is known about the files in the variables.
    async fn refresh(&mut self) {
        for (pre, p) in [("file.Orig", self.orig.clone()), ("folder.Orig", self.orig.clone()), ("file", self.work.clone()), ("folder", self.work.clone())] {
            // A folder's own folder is itself, not the one around it.
            let folder = if p.is_dir() { Some(p.as_path()) } else { p.parent() };
            let text = |x: Option<&std::ffi::OsStr>| x.unwrap_or_default().to_string_lossy().to_string();
            if pre.starts_with("folder") {
                // While a half-made file is worked on, its folder is the original's.
                let folder = if folder.is_some_and(|f| f.starts_with(&self.dir)) { self.orig.parent() } else { folder };
                self.vars.set(&format!("{pre}.FullName"), folder.unwrap_or(Path::new("")).display());
                self.vars.set(&format!("{pre}.Name"), text(folder.and_then(Path::file_name)));
                continue;
            }
            let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            self.vars.set(&format!("{pre}.FullName"), p.display());
            self.vars.set(&format!("{pre}.Name"), text(p.file_name()));
            self.vars.set(&format!("{pre}.NameNoExtension"), text(p.file_stem()));
            self.vars.set(&format!("{pre}.Extension"), &ext);
            self.vars.set(&format!("{pre}.Size"), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0));
            if pre == "file" {
                self.vars.set("ext", &ext);
            }
        }
        if let Some(l) = &self.job.library {
            self.vars.set("library.Name", &l.name);
            self.vars.set("library.Path", &l.path);
        }
        let now = crate::day::swedish(time::OffsetDateTime::now_utc());
        self.vars.set("date", now.date());
        self.vars.set("time", format!("{:02}:{:02}", now.hour(), now.minute()));
        self.vars.set("temp", self.dir.display());
        let Some(p) = &self.probe else { return };
        self.vars.set("duration", p.duration().unwrap_or(0.0).round());
        if let Some(v) = p.video() {
            self.vars.set("video.Width", v.width.unwrap_or(0));
            self.vars.set("video.Height", v.height.unwrap_or(0));
            self.vars.set("video.Codec", v.codec_name.as_deref().unwrap_or_default());
            self.vars.set("video.Bitrate", p.video_kbps().unwrap_or(0));
            self.vars.set("video.FPS", v.fps().map(|f| format!("{f:.3}")).unwrap_or_default());
            self.vars.set("video.Resolution", ["4K", "1080p", "720p", "SD"][flows::resolution(p)]);
            self.vars.set("video.HDR", flows::is_hdr(p));
        }
        if let Some(a) = p.audio().first() {
            self.vars.set("audio.Codec", a.codec_name.as_deref().unwrap_or_default());
            self.vars.set("audio.Channels", a.channels.unwrap_or(0));
            self.vars.set("audio.Language", a.language().unwrap_or_default());
            self.vars.set("audio.Bitrate", a.bps().unwrap_or(0) / 1000);
        }
    }

    // ---------- putting files in their places ----------

    /// Boxes may only write where films and downloads are: never in the
    /// server's own data, whatever a flow or a file's name says.
    pub(super) async fn allowed(&self, p: &Path) -> anyhow::Result<()> {
        let own = p.starts_with(&self.dir) && !p.components().any(|x| matches!(x, std::path::Component::ParentDir));
        ensure!(own || inside(self.s, p).await?, "{} is outside the libraries' folders, so flows can't change anything there", p.display());
        Ok(())
    }

    /// Takes a file or folder away: to the recycle bin if there is one.
    async fn away(&mut self, p: &Path) -> anyhow::Result<()> {
        self.allowed(p).await?;
        self.not_a_library(p).await?;
        super::super::retire(self.s, p, self.log).await.map(drop)
    }

    /// The same for the file the flow works on.
    async fn original_away(&mut self, p: &Path) -> anyhow::Result<()> {
        self.allowed(p).await?;
        self.not_a_library(p).await?;
        self.retire_original(p).await
    }

    /// Only of the job's own file is it known when the new version is ready,
    /// not of others that a flow in a flow works on.
    async fn retire_original(&mut self, p: &Path) -> anyhow::Result<()> {
        if self.depth == 0 {
            super::super::retire_original(self.s, self.job.id, p, self.doubt.clone(), self.log).await
        } else {
            super::super::retire(self.s, p, self.log).await.map(drop)
        }
    }

    /// A library's own folder, and one with libraries in it, is never moved
    /// or removed.
    async fn not_a_library(&self, p: &Path) -> anyhow::Result<()> {
        let c = &self.s.config;
        let libs = super::super::libraries(&self.s.db).await?;
        let kept = c.movie_dirs.iter().chain(&c.show_dirs).chain(&c.recycle_dir).cloned().chain(libs.iter().map(|l| PathBuf::from(&l.path)));
        for k in kept.chain([PathBuf::from("/media")]) {
            ensure!(!k.starts_with(p), "{} is a library's folder", p.display());
        }
        Ok(())
    }

    /// Moves or copies `from` to `to`. A file that is there already goes to
    /// the recycle bin; without one, nothing is written over.
    /// A finished file to where a box saves it.
    pub(super) async fn save_beside(&mut self, from: &Path, to: &Path) -> anyhow::Result<()> {
        self.put(from, to, false).await
    }
    async fn put(&mut self, from: &Path, to: &Path, copy: bool) -> anyhow::Result<()> {
        self.allowed(to).await?;
        if from == to {
            return Ok(());
        }
        if let Some(d) = to.parent() {
            tokio::fs::create_dir_all(d).await.with_context(|| format!("could not make the folder {}", d.display()))?;
        }
        // Written whole under another name first.
        let half = to.with_file_name(format!(".{}.lunarwave-tmp", crate::unique()));
        if copy || tokio::fs::rename(from, &half).await.is_err() {
            super::super::copy_whole(from, &half).await.with_context(|| format!("could not write to {}", to.display()))?;
        }
        if to.exists() {
            if self.s.config.recycle_dir.is_none() || to.is_dir() {
                if !from.exists() {
                    tokio::fs::rename(&half, from).await?;
                }
                let _ = tokio::fs::remove_file(&half).await;
                bail!("{} is there already", to.display());
            }
            super::super::retire(self.s, to, self.log).await?;
        }
        tokio::fs::rename(&half, to).await?;
        if !copy && from.exists() {
            tokio::fs::remove_file(from).await?;
        }
        self.log.line(format!("{} {}", if copy { "Copied to" } else { "Moved to" }, to.display()));
        Ok(())
    }

    /// The original gives way to the new file, under the original's name.
    pub(super) async fn replace_original(&mut self) -> anyhow::Result<()> {
        build::finish(self).await?;
        // A test hasn't made the new file it speaks of.
        if self.work == self.orig && !(self.dry && !self.plan.changes.is_empty()) {
            return Ok(());
        }
        let ext = self.work.extension().unwrap_or_default().to_os_string();
        let to = self.orig.with_extension(ext);
        if self.would(format!("replace the original with {}", name_of(&to))) {
            return Ok(());
        }
        ensure!(self.orig.is_file(), "the original isn't there any more");
        ensure!(stamp(&self.orig).await == self.orig_stamp, "{}. Run it again to convert the new file", super::super::REPLACED);
        ensure!(to == self.orig || !to.exists(), "{} is already there next to it. Remove one of the two first", name_of(&to));
        super::super::set_stage(self.s, self.job.id, "Replace the original").await;
        // Beside the original first: then the swap itself is quick.
        let half = to.with_file_name(format!(".{}.lunarwave-tmp", crate::unique()));
        if tokio::fs::rename(&self.work, &half).await.is_err() {
            super::super::copy_whole(&self.work, &half).await?;
        }
        let orig = self.orig.clone();
        if let Err(e) = self.retire_original(&orig).await {
            if orig.exists() {
                let _ = tokio::fs::remove_file(&half).await;
            }
            return Err(e);
        }
        tokio::fs::rename(&half, &to).await?;
        self.log.line(format!("Saved {}", to.display()));
        self.placed = Some(to.clone());
        self.orig_stamp = stamp(&to).await;
        self.orig = to.clone();
        self.work = to;
        self.reread().await;
        Ok(())
    }

    /// Notes a change for the history. True in a test: then don't do it.
    pub(super) fn would(&mut self, what: String) -> bool {
        self.plan.changes.push(what);
        self.dry
    }
}

/// Links are followed first: the part of the path that is there already.
fn real(p: &Path) -> PathBuf {
    p.ancestors().find_map(|a| Some(a.canonicalize().ok()?.join(p.strip_prefix(a).ok()?))).unwrap_or(p.to_path_buf())
}

/// Whether a path is in a folder with films, shows or downloads.
pub async fn inside(s: &AppState, p: &Path) -> anyhow::Result<bool> {
    let c = &s.config;
    if !p.is_absolute() || p.components().any(|x| matches!(x, std::path::Component::ParentDir)) {
        return Ok(false);
    }
    let mut roots: Vec<PathBuf> = c.movie_dirs.iter().chain(&c.show_dirs).chain(&c.recycle_dir).cloned().collect();
    roots.push("/media".into());
    for l in super::super::libraries(&s.db).await? {
        roots.push(l.path.into());
    }
    let at = real(p);
    Ok(roots.iter().any(|r| r.components().count() > 1 && at.starts_with(real(r))) && !at.starts_with(real(&c.data_dir)))
}

fn is_url(p: &Path) -> bool {
    let p = p.to_string_lossy();
    p.starts_with("http:/") || p.starts_with("https:/")
}

pub(super) fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

/// A box being run: its settings, with the variables put in.
pub(super) struct Set<'r, 'a> {
    pub m: &'r More,
    pub r: &'r mut Run<'a>,
}

impl<'r, 'a> Set<'r, 'a> {
    /// As it is written, without the variables.
    pub fn raw(&self, k: &str) -> String {
        match self.m.set.get(k) {
            Some(Value::String(t)) => t.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
            _ => String::new(),
        }
    }
    pub fn text(&self, k: &str) -> String {
        self.r.vars.fill(&self.raw(k)).trim().to_string()
    }
    pub fn num(&self, k: &str) -> Option<f64> {
        text::number(&self.text(k))
    }
    pub fn int(&self, k: &str, or: u32) -> u32 {
        self.num(k).filter(|n| *n >= 0.0).map_or(or, |n| n as u32)
    }
    pub fn yes(&self, k: &str) -> bool {
        self.text(k) == "true"
    }
    pub fn list(&self, k: &str) -> Vec<String> {
        self.text(k).split([',', '\n']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
    }
    /// A path; what isn't whole counts from the original's folder.
    pub fn path(&self, k: &str) -> anyhow::Result<PathBuf> {
        let t = self.text(k);
        ensure!(!t.is_empty(), "the box has no {k} filled in");
        ensure!(!t.contains('{'), "{t}: a variable in it isn't known");
        let p = if t.starts_with('/') { PathBuf::from(t) } else { self.r.orig.parent().unwrap_or(Path::new("/")).join(t) };
        // The server's own data (its database, its keys) isn't for flows.
        ensure!(p.starts_with(&self.r.dir) || !real(&p).starts_with(real(&self.r.s.config.data_dir)), "{} is the server's own data", p.display());
        Ok(p)
    }
    pub fn path_or(&self, k: &str, or: &Path) -> anyhow::Result<PathBuf> {
        if self.text(k).is_empty() { Ok(or.to_path_buf()) } else { self.path(k) }
    }
    pub fn yn(&self, b: bool) -> anyhow::Result<Go> {
        Ok(Go::Out(if b { 0 } else { 1 }))
    }

    pub async fn run(&mut self) -> anyhow::Result<Go> {
        let spec = super::spec(&self.m.kind).with_context(|| format!("there is no box called {}", self.m.kind))?;
        if let Some(what) = super::missing(&self.r.s.config, spec) {
            if what == "scripts" {
                bail!("scripts are switched off. Add the variable LUNARWAVE_SCRIPTS with the value 1 to the container to allow them");
            }
            bail!("the server doesn't have what this box needs: {what}");
        }
        let kind = self.m.kind.as_str();
        // Boxes that need the finished file wait for the changes before them.
        if !kind.starts_with("b_") && !build::can_wait(kind) {
            build::finish(self.r).await?;
        }
        Box::pin(async {
            match spec.group_name() {
                "bvideo" | "baudio" | "btracks" => build::run(self).await,
                "bsubs" => subs::run(self).await,
                "fcheck" | "vcheck" => checks::run(self).await,
                "vtools" => video::run(self).await,
                "afile" => audio::run(self).await,
                "images" | "books" => images::run(self).await,
                "meta" | "servers" => meta::run(self).await,
                "notify" | "web" => web::run(self).await,
                "script" => script::run(self).await,
                _ => self.files_and_logic().await,
            }
        })
        .await
    }

    /// Where a finished file goes: folder, a new name, the library's folders.
    fn target(&self) -> anyhow::Result<PathBuf> {
        let mut to = self.path("folder")?;
        if self.yes("keep_folders") {
            if let Some(rel) = self.r.job.library.as_ref().and_then(|l| self.r.orig.parent()?.strip_prefix(&l.path).ok()) {
                to.push(rel);
            }
        }
        let name = self.text("new_name");
        ensure!(!name.contains('{'), "{name}: a variable in it isn't known");
        if name.is_empty() {
            to.push(name_of(&self.r.work));
        } else {
            let ext = self.r.work.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            to.push(if name.to_lowercase().ends_with(&ext.to_lowercase()) { name } else { name + &ext });
        }
        Ok(to)
    }

    pub(super) async fn move_to(&mut self, to: PathBuf, delete_original: bool) -> anyhow::Result<()> {
        let r = &mut *self.r;
        if r.would(format!("move the file to {}", to.display())) {
            return Ok(());
        }
        let (from, orig) = (r.work.clone(), r.orig.clone());
        r.put(&from, &to, false).await?;
        if from != orig && delete_original && orig != to && orig.is_file() {
            r.original_away(&orig).await?;
        }
        r.placed = Some(to.clone());
        if from == orig {
            r.orig = to.clone();
            r.orig_stamp = stamp(&to).await;
        }
        r.work = to;
        r.reread().await;
        Ok(())
    }

    async fn property(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT value FROM file_properties WHERE path IN (?, ?) AND name = ?")
            .bind(&self.r.job.path)
            .bind(self.r.orig.to_string_lossy().to_string())
            .bind(name.to_lowercase())
            .fetch_optional(&self.r.s.db)
            .await?)
    }
    async fn save_property(&self, name: &str, value: &str) -> anyhow::Result<()> {
        sqlx::query("INSERT OR REPLACE INTO file_properties (path, name, value) VALUES (?, ?, ?)")
            .bind(&self.r.job.path)
            .bind(name.to_lowercase())
            .bind(value)
            .execute(&self.r.s.db)
            .await?;
        Ok(())
    }

    /// Runs another flow on each of these.
    async fn each(&mut self, items: Vec<String>, files: bool) -> anyhow::Result<Go> {
        let id = self.num("flow").unwrap_or(-1.0) as i64;
        let flow = self.r.all.iter().find(|f| f.id == id).context("pick the flow to run in the box")?.clone();
        ensure!(self.r.depth < 3, "flows run each other too deep");
        ensure!(items.len() <= 5000, "{} is too many at a time", items.len());
        let what = if files { "files" } else { "lines" };
        if self.r.would(format!("run the flow {} on {} {what}", flow.name, items.len())) {
            return Ok(Go::Out(0));
        }
        let (total, mut failed) = (items.len(), 0);
        for (i, item) in items.into_iter().enumerate() {
            self.r.stopped()?;
            self.r.log.line(format!("{} of {total}: {item}", i + 1));
            let r = &mut *self.r;
            let orig = if files { PathBuf::from(&item) } else { r.work.clone() };
            let mut inner = Run::new(r.s, r.job, r.all, &mut *r.log, false, orig, r.depth + 1).await;
            for (k, v) in &r.vars.0 {
                inner.vars.0.entry(k.clone()).or_insert_with(|| v.clone());
            }
            inner.vars.set("item", &item);
            inner.vars.set("index", i);
            let done = Box::pin(inner.go(&flow)).await;
            inner.clear().await;
            if let Err(e) = done {
                failed += 1;
                self.r.log.line(format!("Failed: {e:#}"));
            }
        }
        ensure!(failed == 0, "{failed} of {total} {what} failed");
        Ok(Go::Out(0))
    }

    /// Packs a file or folder with 7-Zip.
    async fn pack(&mut self, ext: &str) -> anyhow::Result<Go> {
        let from = self.path_or("path", &self.r.work)?;
        let to = self.text("output_file");
        if self.r.would(format!("pack {} into .{ext}", name_of(&from))) {
            return Ok(Go::Out(0));
        }
        let half = self.r.fresh(ext).await?;
        let args = ["a", if ext == "zip" { "-tzip" } else { "-t7z" }, "-y", "-bd"].map(String::from).into_iter();
        let args = args.chain([half.display().to_string(), from.display().to_string()]).collect::<Vec<_>>();
        script::tool("7z", &args, 6 * 3600, self.r).await?;
        if to.is_empty() {
            self.r.set_work(half).await;
        } else {
            let to = self.path("output_file")?;
            self.r.put(&half, &to, false).await?;
        }
        Ok(Go::Out(0))
    }

    pub(super) async fn files_and_logic(&mut self) -> anyhow::Result<Go> {
        let next = Ok(Go::Out(0));
        match self.m.kind.as_str() {
            // --- where a flow starts ---
            "input_folder" => ensure!(self.r.orig.is_dir(), "this flow takes folders, and this isn't one"),
            "input_url" => ensure!(is_url(&self.r.orig), "this flow takes web addresses, and this isn't one"),
            "video_file" => ensure!(self.r.probe.as_ref().is_some_and(|p| p.video().is_some()), "this isn't a video"),
            "audio_file" => ensure!(self.r.probe.as_ref().is_some_and(|p| !p.audio().is_empty()), "this isn't a sound file"),
            "image_file" | "book_input" => ensure!(self.r.orig.is_file(), "the file isn't there"),
            // --- files ---
            "copy_file" => {
                let to = self.target()?;
                if self.r.would(format!("copy the file to {}", to.display())) {
                    return next;
                }
                let from = self.r.work.clone();
                self.r.put(&from, &to, true).await?;
            }
            "move_file" => {
                let to = self.target()?;
                self.move_to(to, self.yes("delete_original")).await?;
            }
            "output_path" => {
                let to = self.target()?;
                self.move_to(to, false).await?;
            }
            "library_output" => {
                if self.text("folder").is_empty() {
                    self.r.replace_original().await?;
                } else {
                    let to = self.target()?;
                    self.move_to(to, self.yes("delete_original")).await?;
                }
            }
            "replace_original" => self.r.replace_original().await?,
            "original_file" => {
                let o = self.r.orig.clone();
                self.r.set_work(o).await;
            }
            "set_working_file" => {
                let p = self.path("path")?;
                ensure!(p.exists() || self.r.dry, "there is no file at {}", p.display());
                self.r.allowed(&p).await?;
                self.r.set_work(p).await;
            }
            "renamer" => {
                let name = self.text("new_name");
                ensure!(!name.is_empty() && !name.contains('{'), "the new name is empty, or a variable in it isn't known");
                self.rename(name).await?;
            }
            "filename_pattern_replacer" => {
                let old = self.r.work.file_stem().unwrap_or_default().to_string_lossy().to_string();
                let mut name = old.clone();
                for (find, put) in text::arrows(&self.raw("replacements")) {
                    let find = match find.strip_prefix('/').and_then(|f| f.strip_suffix('/')) {
                        Some(e) => text::expression(e),
                        None => text::expression(&regex::escape(&find)),
                    };
                    name = find.replace_all(&name, self.r.vars.fill(&put).as_str()).into_owned();
                }
                if name == old {
                    return Ok(Go::Out(1));
                }
                self.rename(name).await?;
            }
            "create_folder" => {
                let p = self.path("folder")?;
                self.r.allowed(&p).await?;
                if !self.r.would(format!("make the folder {}", p.display())) {
                    tokio::fs::create_dir_all(&p).await?;
                }
            }
            "delete" => {
                let p = self.path("path")?;
                if !p.exists() || self.r.would(format!("remove {}", p.display())) {
                    return next;
                }
                self.r.away(&p).await?;
            }
            "delete_original" => {
                let o = self.r.orig.clone();
                if !o.is_file() || self.r.would("remove the original".into()) {
                    return next;
                }
                ensure!(self.r.placed.as_ref() != Some(&o), "the original's place has the new file now, so there is no original to remove");
                self.r.original_away(&o).await?;
                if self.r.placed.is_none() && self.r.work == o {
                    self.r.plan.skipped = Some("the flow removed the file".into());
                    return Ok(Go::Done);
                }
            }
            "delete_source_folder" => {
                let Some(d) = self.r.orig.parent().map(Path::to_path_buf) else { return Ok(Go::Out(1)) };
                let is_library = self.r.not_a_library(&d).await.is_err();
                let (dir, own, keep) = (d.clone(), self.r.dir.clone(), self.r.work.clone());
                let video = walkdir::WalkDir::new(&dir).into_iter().filter_map(Result::ok).any(|e| !e.path().starts_with(&own) && crate::names::is_video(e.path()));
                // The result can lie in it too: then it stays.
                let inside = keep.starts_with(&d) && !keep.starts_with(&own) || self.r.placed.as_ref().is_some_and(|p| p.starts_with(&d));
                if is_library || inside || (self.yes("if_empty") && video) {
                    self.r.log.line("The folder stays.");
                    return Ok(Go::Out(1));
                }
                if self.r.would(format!("remove the folder {}", d.display())) {
                    return next;
                }
                // The file that is worked on may be in there: out of the way first.
                if keep.starts_with(&own) {
                    let safe = d.with_file_name(format!(".lunarwave-{}-{}", self.r.job.id, crate::unique()));
                    tokio::fs::create_dir_all(&safe).await?;
                    let to = safe.join(name_of(&keep));
                    tokio::fs::rename(&keep, &to).await?;
                    let _ = tokio::fs::remove_dir_all(&own).await;
                    self.r.dir = safe;
                    self.r.work = to;
                }
                self.r.away(&d).await?;
            }
            "move_folder" => {
                let (from, into) = (self.path("path")?, self.path("folder")?);
                ensure!(from.is_dir(), "there is no folder at {}", from.display());
                let to = into.join(name_of(&from));
                self.r.allowed(&from).await?;
                self.r.allowed(&to).await?;
                self.r.not_a_library(&from).await?;
                ensure!(!to.starts_with(&from), "a folder can't be moved into itself");
                ensure!(!to.exists(), "{} is there already", to.display());
                if self.r.would(format!("move the folder {} to {}", from.display(), to.display())) {
                    return next;
                }
                tokio::fs::create_dir_all(&into).await?;
                if tokio::fs::rename(&from, &to).await.is_err() {
                    copy_folder(&from, &to).await?;
                    tokio::fs::remove_dir_all(&from).await?;
                }
                let moved = |p: &Path| p.strip_prefix(&from).map(|x| if x.as_os_str().is_empty() { to.clone() } else { to.join(x) }).unwrap_or(p.to_path_buf());
                let r = &mut *self.r;
                (r.orig, r.dir, r.placed) = (moved(&r.orig), moved(&r.dir), Some(moved(r.placed.as_ref().unwrap_or(&r.orig))));
                r.work = moved(&r.work);
                r.reread().await;
            }
            "touch" => {
                let p = self.path_or("file", &self.r.work)?;
                self.r.allowed(&p).await?;
                if !self.r.would(format!("set the date of {} to now", name_of(&p))) {
                    std::fs::File::open(&p)?.set_modified(std::time::SystemTime::now())?;
                    if p == self.r.orig {
                        self.r.orig_stamp = stamp(&p).await;
                    }
                }
            }
            "write_text" => {
                let p = self.path("path")?;
                self.r.allowed(&p).await?;
                ensure!(!crate::names::is_video(&p), "this would write over a film");
                if self.r.would(format!("write text to {}", p.display())) {
                    return next;
                }
                let t = self.r.vars.fill(&self.raw("text"));
                if let Some(d) = p.parent() {
                    tokio::fs::create_dir_all(d).await?;
                }
                use tokio::io::AsyncWriteExt;
                let add = self.yes("append");
                let mut f = tokio::fs::OpenOptions::new().create(true).write(true).append(add).truncate(!add).open(&p).await?;
                f.write_all(format!("{t}\n").as_bytes()).await?;
                f.flush().await?;
            }
            "seven_zip" => return self.pack("7z").await,
            "zip" => return self.pack("zip").await,
            "unpack" => {
                let from = self.path_or("file", &self.r.work)?;
                let to = if self.text("folder").is_empty() { from.with_extension("") } else { self.path("folder")? };
                self.r.allowed(&to).await?;
                if self.r.would(format!("unpack {} to {}", name_of(&from), to.display())) {
                    return next;
                }
                unpack(&from, &to, self.r).await?;
            }
            "md5" | "sha1" | "sha256" | "sha512" => {
                use sha1::Digest;
                let p = self.r.work.clone();
                let sum = match self.m.kind.as_str() {
                    "md5" => hash_file(&p, md5::Md5::new()).await?,
                    "sha1" => hash_file(&p, sha1::Sha1::new()).await?,
                    "sha256" => hash_file(&p, sha2::Sha256::new()).await?,
                    _ => hash_file(&p, sha2::Sha512::new()).await?,
                };
                self.r.log.line(format!("{}: {sum}", self.m.kind.to_uppercase()));
                self.r.vars.set(&self.m.kind, &sum);
                self.r.vars.set("Checksum", &sum);
            }
            // --- flow and variables ---
            "complete_flow" => return Ok(Go::Done),
            "fail_reason_matches" => {
                let last: Option<Option<String>> = sqlx::query_scalar("SELECT note FROM jobs WHERE path = ? AND status = 'failed' ORDER BY id DESC LIMIT 1")
                    .bind(&self.r.job.path)
                    .fetch_optional(&self.r.s.db)
                    .await?;
                return self.yn(last.flatten().is_some_and(|n| text::matches(&n, &self.text("pattern"))));
            }
            "if_boolean" => {
                let v = self.r.vars.get(&self.raw("name")).unwrap_or_default().to_lowercase();
                return self.yn(matches!(v.as_str(), "true" | "1" | "yes" | "on"));
            }
            "if_string" => {
                let v = self.r.vars.get(&self.raw("name")).unwrap_or_default().to_string();
                let l = self.raw("list");
                let l = text::lines(&l);
                return Ok(Go::Out(l.iter().position(|w| text::matches(&v, &self.r.vars.fill(w))).unwrap_or(l.len()).min(20)));
            }
            "matches" | "matches_all" => {
                let cases = text::arrows(&self.raw("cases"));
                // "{video.Height} => >=1080": what isn't a variable is compared as it is.
                let fits = |(v, w): &(String, String)| {
                    let v = if v.contains('{') { self.r.vars.fill(v) } else { self.r.vars.get(v).unwrap_or(v).to_string() };
                    text::matches(&v, &self.r.vars.fill(w))
                };
                if self.m.kind == "matches_all" {
                    return self.yn(cases.iter().all(fits));
                }
                return Ok(Go::Out(cases.iter().position(fits).unwrap_or(cases.len()).min(20)));
            }
            "folder_iterator" => {
                let d = self.path("folder")?;
                ensure!(d.is_dir(), "there is no folder at {}", d.display());
                let (deep, like) = (self.yes("recursive"), self.text("only_files"));
                let mut files: Vec<String> = walkdir::WalkDir::new(&d)
                    .max_depth(if deep { 20 } else { 1 })
                    .into_iter()
                    .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'))
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_file() && text::matches(&e.file_name().to_string_lossy(), &like))
                    .map(|e| e.path().to_string_lossy().to_string())
                    .collect();
                files.sort();
                return self.each(files, true).await;
            }
            "list_iterator" => {
                let l = self.r.vars.fill(&self.raw("list"));
                return self.each(text::lines(&l).into_iter().map(String::from).collect(), false).await;
            }
            "is_docker" => return self.yn(Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()),
            "is_linux" => return self.yn(cfg!(target_os = "linux")),
            "is_macos" => return self.yn(cfg!(target_os = "macos")),
            "is_windows" => return self.yn(cfg!(target_os = "windows")),
            "is_processing_on_agent" => {
                let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
                return self.yn(text::matches(&host, &self.text("name")));
            }
            "log" => {
                let l = format!("{}{}", match self.text("level").as_str() { "warning" => "Warning: ", "error" => "Error: ", _ => "" }, self.r.vars.fill(&self.raw("text")));
                self.r.log.line(l);
            }
            "log_contains" => return self.yn(text::matches(&self.r.log.0, &self.text("pattern"))),
            "log_image" => {
                let p = self.path("image")?;
                let size = probe::probe(&p.to_string_lossy()).await.ok().and_then(|p| p.streams.first().map(|v| (v.width.unwrap_or(0), v.height.unwrap_or(0))));
                self.r.log.line(format!("Picture: {} ({})", p.display(), size.map_or("can't be read".into(), |(w, h)| format!("{w}x{h}"))));
            }
            "log_variables" => {
                let all: Vec<String> = self.r.vars.0.iter().map(|(k, v)| format!("  {k} = {v}")).collect();
                all.iter().for_each(|l| self.r.log.line(l));
            }
            "random" => {
                use rand::Rng;
                return Ok(Go::Out(rand::thread_rng().gen_range(0..self.m.outputs())));
            }
            "reprocess" => {
                let minutes = self.int("minutes", 0);
                let other = self.num("flow").map(|n| n as i64).filter(|id| self.r.all.iter().any(|f| f.id == *id));
                if self.r.would(format!("put the file in the queue again{}", if minutes > 0 { format!(" in {minutes} minutes") } else { String::new() })) {
                    return next;
                }
                let day: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE path = ? AND datetime(created_at) > datetime('now', '-1 day')")
                    .bind(&self.r.job.path)
                    .fetch_one(&self.r.s.db)
                    .await?;
                ensure!(day < 10, "the file has been in the queue {day} times in a day, so it isn't put there again");
                let at = time::OffsetDateTime::now_utc() + time::Duration::minutes(minutes.into());
                // With another flow it is on its own: a library's files always
                // get the flow the library has.
                let library = self.r.job.library.as_ref().filter(|l| other.is_none_or(|f| Some(f) == l.flow_id)).map(|l| l.id);
                sqlx::query("INSERT INTO jobs (library_id, flow_id, action, path, created_at, not_before) VALUES (?, ?, 'flow', ?, ?, ?)")
                    .bind(library)
                    .bind(other.or(self.r.job.flow_id))
                    .bind(self.r.orig.to_string_lossy().to_string())
                    .bind(crate::now())
                    .bind(at.unix_timestamp())
                    .execute(&self.r.s.db)
                    .await?;
            }
            "set_file_property" => {
                let (n, v) = (self.text("name"), self.text("value"));
                ensure!(!n.is_empty(), "the box has no name filled in");
                if !self.r.would(format!("remember {n} = {v}")) {
                    self.save_property(&n, &v).await?;
                }
            }
            "file_property_exists" => return self.yn(self.property(&self.text("name")).await?.is_some()),
            "file_property_matches" => {
                let v = self.property(&self.text("name")).await?;
                return self.yn(v.is_some_and(|v| text::matches(&v, &self.text("pattern"))));
            }
            "tag" => {
                let mut t = self.list("tags");
                ensure!(!t.is_empty(), "the box has no labels filled in");
                if !self.r.would(format!("labels: {}", t.join(", "))) {
                    t.extend(self.property("tags").await?.unwrap_or_default().split(", ").map(String::from).filter(|x| !x.is_empty()));
                    t.sort();
                    t.dedup();
                    self.save_property("tags", &t.join(", ")).await?;
                }
            }
            "set_variable" => {
                let (n, v) = (self.raw("name"), self.r.vars.fill(&self.raw("value")));
                self.r.vars.set(&n, v);
            }
            "sleep" => {
                let mut left = u64::from(self.int("milliseconds", 1000)).min(24 * 3600 * 1000);
                while left > 0 && !self.r.dry {
                    self.r.stopped()?;
                    let now = left.min(1000);
                    tokio::time::sleep(std::time::Duration::from_millis(now)).await;
                    left -= now;
                }
            }
            "variable_exists" => return self.yn(self.r.vars.get(&self.raw("name")).is_some_and(|v| !v.is_empty())),
            "variable_match" => return self.yn(self.r.vars.get(&self.raw("name")).is_some_and(|v| text::matches(v, &self.text("pattern")))),
            "function" => return script::function(self).await,
            other => bail!("nothing knows how to run the box {other}"),
        }
        next
    }

    /// Another name for the working file; its ending stays.
    pub(super) async fn rename(&mut self, name: String) -> anyhow::Result<()> {
        let ext = self.r.work.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let name = name.strip_suffix(&ext).unwrap_or(&name).to_string();
        // Folders in the name count from where the file is.
        let parts: Vec<String> = name.split('/').map(text::file_name).filter(|p| !p.is_empty()).collect();
        ensure!(!parts.is_empty(), "the new name is empty");
        let from = self.r.work.clone();
        let home = if from.starts_with(&self.r.dir) { self.r.orig.parent() } else { from.parent() }.unwrap_or(Path::new("/"));
        let mut to = parts.iter().fold(home.to_path_buf(), |p, x| p.join(x)).into_os_string();
        to.push(&ext);
        let to = PathBuf::from(to);
        if to == from {
            return Ok(());
        }
        // A new file with a new name takes the original's place under it.
        let replaces = from != self.r.orig && from.starts_with(&self.r.dir);
        self.move_to(to, replaces).await
    }
}

pub(super) async fn copy_folder(from: &Path, to: &Path) -> anyhow::Result<()> {
    for e in walkdir::WalkDir::new(from) {
        let e = e?;
        let at = to.join(e.path().strip_prefix(from)?);
        if e.file_type().is_dir() {
            tokio::fs::create_dir_all(&at).await?;
        } else if e.file_type().is_file() {
            super::super::copy_whole(e.path(), &at).await?;
        }
    }
    Ok(())
}

/// Unpacks into a new folder first, so links and paths that lead out of it
/// never reach the libraries.
pub(super) async fn unpack(from: &Path, to: &Path, r: &mut Run<'_>) -> anyhow::Result<()> {
    let half = r.fresh_named("unpacked").await?;
    let args = ["-quiet", "-force-overwrite", "-no-directory", "-output-directory"].map(String::from).into_iter();
    script::tool("unar", &args.chain([half.display().to_string(), from.display().to_string()]).collect::<Vec<_>>(), 6 * 3600, r).await?;
    ensure!(half.is_dir(), "there was nothing in it");
    copy_folder(&half, to).await?;
    let _ = tokio::fs::remove_dir_all(&half).await;
    Ok(())
}

async fn hash_file<D: sha1::Digest + Send + 'static>(p: &Path, mut d: D) -> anyhow::Result<String> {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut f = std::fs::File::open(&p)?;
        let mut buf = vec![0; 1 << 20];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                return Ok(hex::encode(d.finalize()));
            }
            d.update(&buf[..n]);
        }
    })
    .await?
}
