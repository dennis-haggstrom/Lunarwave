//! Radarr (films) and Sonarr (shows): where requests are sent, the
//! same way Seerr does it.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::Arr;

#[derive(Clone)]
pub struct ArrClient {
    http: reqwest::Client,
    cfg: Arr,
}

impl ArrClient {
    pub fn new(cfg: Arr) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("Lunarwave/0.1")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("http client");
        Self { http, cfg }
    }

    /// A question for arr_view.rs, which decides what of the answer is told.
    pub async fn look(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.get(path, query).await
    }

    pub fn key(&self) -> &str {
        &self.cfg.key
    }

    pub(crate) async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        let res = self
            .http
            .get(format!("{}/api/v3/{path}", self.cfg.url))
            .header("X-Api-Key", &self.cfg.key)
            .query(query)
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.cfg.url))?;
        let status = res.status();
        if !status.is_success() {
            bail!("{path}: HTTP {status}");
        }
        Ok(res.json().await?)
    }

    pub(crate) async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let res = self
            .http
            .post(format!("{}/api/v3/{path}", self.cfg.url))
            .header("X-Api-Key", &self.cfg.key)
            .json(body)
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.cfg.url))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("{path}: HTTP {status}: {}", error_text(&text));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub(crate) async fn put(&self, path: &str, body: &Value) -> Result<()> {
        let res = self
            .http
            .put(format!("{}/api/v3/{path}", self.cfg.url))
            .header("X-Api-Key", &self.cfg.key)
            .json(body)
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.cfg.url))?;
        let status = res.status();
        if !status.is_success() {
            bail!("{path}: HTTP {status}: {}", error_text(&res.text().await.unwrap_or_default()));
        }
        Ok(())
    }

    /// Asks Radarr/Sonarr to import a finished file or folder (what a
    /// download client would do), moving it into the library.
    pub async fn import_path(&self, films: bool, path: &str) -> Result<()> {
        let name = if films {
            "DownloadedMoviesScan"
        } else {
            "DownloadedEpisodesScan"
        };
        self.post(
            "command",
            &json!({ "name": name, "path": path, "downloadClientId": own_mark(), "importMode": "Move" }),
        )
        .await
        .map(|_| ())
    }

    /// Whether Radarr/Sonarr is importing, or has imports waiting.
    pub async fn is_importing(&self) -> Result<bool> {
        let list = self.get("command", &[]).await?;
        Ok(list.as_array().into_iter().flatten().any(|c| {
            let is = |k: &str, any: &[&str]| c[k].as_str().is_some_and(|v| any.iter().any(|a| v.eq_ignore_ascii_case(a)));
            is("status", &["queued", "started"]) && is("name", &["DownloadedMoviesScan", "DownloadedEpisodesScan", "ManualImport"])
        }))
    }

    /// The film or show whose folder this file is in. The folders may be called
    /// something else there, so the folder's own name counts too.
    pub async fn by_path(&self, films: bool, path: &str) -> Result<Option<Value>> {
        let list = self.get(if films { "movie" } else { "series" }, &[]).await?;
        let list = list.as_array().cloned().unwrap_or_default();
        let at = std::path::Path::new(path);
        let folder = |m: &Value| m["path"].as_str().map(|p| std::path::PathBuf::from(p.trim_end_matches('/')));
        let near = |m: &&Value| folder(m).and_then(|f| Some(f.file_name()?.to_owned())).is_some_and(|n| at.ancestors().skip(1).take(3).any(|a| a.file_name() == Some(&n)));
        Ok(list.iter().find(|m| folder(m).is_some_and(|f| at.starts_with(f))).or_else(|| list.iter().find(near)).cloned())
    }

    /// Asks Radarr/Sonarr to look at one film's or show's folder again.
    pub async fn refresh(&self, films: bool, id: i64) -> Result<()> {
        let body = if films { json!({ "name": "RefreshMovie", "movieIds": [id] }) } else { json!({ "name": "RefreshSeries", "seriesId": id }) };
        self.post("command", &body).await.map(|_| ())
    }

    /// Deletes Radarr's file for a film and searches for it again.
    pub async fn refetch_movie(&self, tmdb_id: i64) -> Result<()> {
        let list = self
            .get("movie", &[("tmdbId", tmdb_id.to_string())])
            .await?;
        let m = list
            .as_array()
            .and_then(|a| a.first())
            .ok_or_else(|| anyhow!("Radarr doesn't have this film"))?;
        let id = m["id"].as_i64().ok_or_else(|| anyhow!("no Radarr id"))?;
        if let Some(file) = m["movieFile"]["id"].as_i64() {
            let res = self
                .http
                .delete(format!("{}/api/v3/moviefile/{file}", self.cfg.url))
                .header("X-Api-Key", &self.cfg.key)
                .send()
                .await?;
            if !res.status().is_success() {
                bail!("Radarr could not delete the file: HTTP {}", res.status());
            }
        }
        self.post(
            "command",
            &json!({ "name": "MoviesSearch", "movieIds": [id] }),
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn delete(&self, path: &str, query: &[(&str, String)]) -> Result<()> {
        let res = self
            .http
            .delete(format!("{}/api/v3/{path}", self.cfg.url))
            .header("X-Api-Key", &self.cfg.key)
            .query(query)
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.cfg.url))?;
        let status = res.status();
        if !status.is_success() && status.as_u16() != 404 {
            bail!("{path}: HTTP {status}: {}", error_text(&res.text().await.unwrap_or_default()));
        }
        Ok(())
    }

    /// The film as Radarr has it, by TMDB id.
    pub async fn movie(&self, tmdb_id: i64) -> Result<Option<Value>> {
        let list = self.get("movie", &[("tmdbId", tmdb_id.to_string())]).await?;
        Ok(list.as_array().and_then(|a| a.first()).filter(|m| m["id"].is_i64()).cloned())
    }

    /// Radarr no longer looks for the film, and what it is downloading of it
    /// stops, with the half download thrown away.
    pub async fn stop_movie(&self, movie: &Value) -> Result<()> {
        let id = movie["id"].as_i64().ok_or_else(|| anyhow!("no Radarr id"))?;
        if movie["monitored"].as_bool() != Some(false) {
            let mut movie = movie.clone();
            movie["monitored"] = json!(false);
            self.put(&format!("movie/{id}"), &movie).await?;
        }
        let q = self.get("queue", &[("page", "1".into()), ("pageSize", "500".into())]).await?;
        for r in q["records"].as_array().into_iter().flatten().filter(|r| r["movieId"].as_i64() == Some(id)) {
            if let Some(line) = r["id"].as_i64() {
                self.delete(&format!("queue/{line}"), &[("removeFromClient", "true".into()), ("blocklist", "false".into()), ("skipRedownload", "true".into())]).await?;
            }
        }
        Ok(())
    }

    /// The names of everything Radarr ever fetched for the film, and where
    /// those files were, as Radarr sees them.
    pub async fn all_fetched_for(&self, movie: i64) -> Result<(Vec<String>, Vec<String>)> {
        let h = self.get("history/movie", &[("movieId", movie.to_string())]).await?;
        let (mut names, mut paths) = (Vec::new(), Vec::new());
        for r in h.as_array().into_iter().flatten().filter(|r| r["movieId"].as_i64() == Some(movie)) {
            names.extend(r["sourceTitle"].as_str().map(str::to_string));
            paths.extend(r["data"]["droppedPath"].as_str().map(str::to_string));
        }
        Ok((names, paths))
    }

    /// Removes a film from Radarr with what is left of its files, and adds an
    /// exclusion so lists don't add it back.
    pub async fn remove_movie(&self, id: i64) -> Result<()> {
        self.delete(&format!("movie/{id}"), &[("deleteFiles", "true".into()), ("addImportExclusion", "true".into())]).await
    }

    /// Removes a show from Sonarr with its files, with an import-list
    /// exclusion. Returns false when Sonarr didn't have it.
    pub async fn remove_show(&self, tvdb_id: i64) -> Result<bool> {
        let list = self.get("series", &[("tvdbId", tvdb_id.to_string())]).await?;
        let Some(id) = list.as_array().and_then(|a| a.first()).and_then(|m| m["id"].as_i64()) else {
            return Ok(false);
        };
        self.delete(
            &format!("series/{id}"),
            &[("deleteFiles", "true".into()), ("addImportListExclusion", "true".into())],
        )
        .await?;
        Ok(true)
    }

    /// A new request lifts the exclusion a removal put on the film/show.
    async fn lift_exclusion(&self, films: bool, id: i64) {
        let (path, field) = if films { ("exclusions", "tmdbId") } else { ("importlistexclusion", "tvdbId") };
        let Ok(list) = self.get(path, &[]).await else { return };
        let found: Vec<i64> = list
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|e| e[field].as_i64() == Some(id))
                    .filter_map(|e| e["id"].as_i64())
                    .collect()
            })
            .unwrap_or_default();
        for ex in found {
            if let Err(e) = self.delete(&format!("{path}/{ex}"), &[]).await {
                tracing::warn!("could not lift the exclusion: {e:#}");
            }
        }
    }

    /// The configured root folder, or the first one with free space.
    async fn root_folder(&self) -> Result<String> {
        if let Some(r) = &self.cfg.root_folder {
            return Ok(r.clone());
        }
        let roots = self.get("rootfolder", &[]).await?;
        roots
            .as_array()
            .and_then(|a| a.iter().find_map(|r| r["path"].as_str().map(str::to_owned)))
            .ok_or_else(|| anyhow!("no root folder is set up"))
    }

    /// The configured quality profile (by name or id), or the first one.
    async fn quality_profile(&self) -> Result<i64> {
        let profiles = self.get("qualityprofile", &[]).await?;
        let list = profiles.as_array().cloned().unwrap_or_default();
        let pick = match &self.cfg.quality_profile {
            Some(want) => list.iter().find(|p| {
                p["id"].as_i64().map(|i| i.to_string()) == Some(want.clone())
                    || p["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(want))
            }),
            None => list.first(),
        };
        pick.and_then(|p| p["id"].as_i64())
            .ok_or_else(|| anyhow!("no quality profile found"))
    }

    pub async fn check(&self) -> Result<String> {
        let s = self.get("system/status", &[]).await?;
        Ok(format!(
            "{} {}",
            s["appName"].as_str().unwrap_or("?"),
            s["version"].as_str().unwrap_or("?")
        ))
    }

    // ---- Radarr ----

    /// Adds a film by TMDB id and starts a search. A film that Radarr
    /// already has, but without its file, is searched for again.
    pub async fn add_movie(&self, tmdb_id: i64) -> Result<()> {
        self.lift_exclusion(true, tmdb_id).await;
        let existing = self
            .get("movie", &[("tmdbId", tmdb_id.to_string())])
            .await?;
        if let Some(have) = existing.as_array().and_then(|a| a.first()) {
            if have["hasFile"].as_bool().unwrap_or(false) {
                return Ok(());
            }
            let id = have["id"].as_i64().ok_or_else(|| anyhow!("no Radarr id"))?;
            if have["monitored"].as_bool() != Some(true) {
                let mut movie = have.clone();
                movie["monitored"] = json!(true);
                self.put(&format!("movie/{id}"), &movie).await?;
            }
            self.post("command", &json!({ "name": "MoviesSearch", "movieIds": [id] })).await?;
            return Ok(());
        }
        let mut movie = self
            .get("movie/lookup/tmdb", &[("tmdbId", tmdb_id.to_string())])
            .await?;
        if movie.is_array() {
            movie = movie[0].clone();
        }
        if movie.is_null() || movie["title"].is_null() {
            bail!("Radarr could not find this film");
        }
        movie["qualityProfileId"] = json!(self.quality_profile().await?);
        movie["rootFolderPath"] = json!(self.root_folder().await?);
        movie["monitored"] = json!(true);
        movie["minimumAvailability"] = json!("released");
        movie["addOptions"] = json!({ "searchForMovie": true });
        self.post("movie", &movie).await?;
        Ok(())
    }

    /// Whether Radarr has downloaded the film.
    pub async fn movie_has_file(&self, tmdb_id: i64) -> Result<bool> {
        let list = self
            .get("movie", &[("tmdbId", tmdb_id.to_string())])
            .await?;
        Ok(list
            .as_array()
            .and_then(|a| a.first())
            .is_some_and(|m| m["hasFile"].as_bool().unwrap_or(false)))
    }

    /// When Radarr got the file it has now, by TMDB id.
    pub async fn file_dates(&self) -> Result<std::collections::HashMap<i64, String>> {
        let list = self.get("movie", &[]).await?;
        Ok(list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["tmdbId"].as_i64()?, m["movieFile"]["dateAdded"].as_str()?.to_owned())))
            .collect())
    }

    // ---- Sonarr ----

    /// Adds a show by its TVDB id (Sonarr's own id) with every season
    /// monitored, and starts searching for episodes.
    /// The seasons Sonarr knows of a show, and which of them it follows.
    pub async fn seasons(&self, tvdb_id: i64) -> Result<Vec<ArrSeason>> {
        let mut found = self.get("series", &[("tvdbId", tvdb_id.to_string())]).await?;
        let have = found.as_array().is_some_and(|a| !a.is_empty());
        if !have {
            found = self.get("series/lookup", &[("term", format!("tvdb:{tvdb_id}"))]).await?;
        }
        let series = &found[0];
        let followed = have && series["monitored"].as_bool() == Some(true);
        Ok(series["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some(ArrSeason {
                    number: s["seasonNumber"].as_i64()?,
                    monitored: followed && s["monitored"].as_bool() == Some(true),
                    episodes: s["statistics"]["totalEpisodeCount"].as_i64(),
                })
            })
            .collect())
    }

    /// Adds a show, or more of one Sonarr has. With `picked`, those seasons
    /// are fetched; none of the others is turned off or removed.
    pub async fn add_show(&self, tvdb_id: i64, picked: Option<&[i64]>) -> Result<()> {
        self.lift_exclusion(false, tvdb_id).await;
        let existing = self
            .get("series", &[("tvdbId", tvdb_id.to_string())])
            .await?;
        if let Some(have) = existing.as_array().and_then(|a| a.first()) {
            if let Some(picked) = picked {
                return self.add_seasons(have, picked).await;
            }
            if have["statistics"]["episodeFileCount"].as_i64().unwrap_or(0) > 0 {
                return Ok(());
            }
            let id = have["id"].as_i64().ok_or_else(|| anyhow!("no Sonarr id"))?;
            let mut series = have.clone();
            series["monitored"] = json!(true);
            if let Some(seasons) = series["seasons"].as_array_mut() {
                // Which seasons were picked in Sonarr stays; with none, all.
                if !seasons.iter().any(|s| s["monitored"].as_bool().unwrap_or(false)) {
                    for s in seasons {
                        s["monitored"] = json!(s["seasonNumber"].as_i64() != Some(0));
                    }
                }
            }
            if series != *have {
                self.put(&format!("series/{id}"), &series).await?;
            }
            self.post("command", &json!({ "name": "SeriesSearch", "seriesId": id })).await?;
            return Ok(());
        }
        let found = self
            .get("series/lookup", &[("term", format!("tvdb:{tvdb_id}"))])
            .await?;
        let mut series = found
            .as_array()
            .and_then(|a| a.first().cloned())
            .ok_or_else(|| anyhow!("Sonarr could not find this show"))?;
        series["qualityProfileId"] = json!(self.quality_profile().await?);
        series["rootFolderPath"] = json!(self.root_folder().await?);
        series["monitored"] = json!(true);
        series["seasonFolder"] = json!(true);
        // Sonarr v3 needs a language profile; v4 ignores it.
        if let Ok(langs) = self.get("languageprofile", &[]).await {
            if let Some(id) = langs
                .as_array()
                .and_then(|a| a.first())
                .and_then(|l| l["id"].as_i64())
            {
                series["languageProfileId"] = json!(id);
            }
        }
        let newest = newest_season(&series);
        if let Some(seasons) = series["seasons"].as_array_mut() {
            for s in seasons {
                let n = s["seasonNumber"].as_i64().unwrap_or(0);
                s["monitored"] = json!(n != 0 && picked.is_none_or(|p| p.contains(&n)));
            }
        }
        series["addOptions"] = match picked {
            // "monitor" would overrule the seasons picked above.
            Some(picked) => {
                // Seasons still to come: only for those who want the newest.
                series["monitorNewItems"] = json!(if newest.is_some_and(|n| picked.contains(&n)) { "all" } else { "none" });
                json!({ "searchForMissingEpisodes": true })
            }
            None => json!({ "searchForMissingEpisodes": true, "monitor": "all" }),
        };
        self.post("series", &series).await?;
        Ok(())
    }

    /// What is downloading right now: TMDB id (films) or TVDB id (shows),
    /// and how much of it is done, 0 to 1. A show's episodes count together.
    pub async fn downloading(&self, films: bool) -> Result<std::collections::HashMap<i64, f64>> {
        let include = if films { "includeMovie" } else { "includeSeries" };
        let q = self
            .get("queue", &[("page", "1".into()), ("pageSize", "500".into()), (include, "true".into())])
            .await?;
        Ok(queue_progress(&q, films))
    }

    /// Finished downloads that Radarr/Sonarr picked for the right film or
    /// show but won't import by itself, because the file's name says
    /// something else ("Harry Potter and the Philosopher's Stone" for the
    /// show "Harry Potter"). Anything else it holds back is left to it.
    pub async fn held_by_name(&self, films: bool) -> Result<Vec<Held>> {
        let q = self.get("queue", &[("page", "1".into()), ("pageSize", "500".into())]).await?;
        let mut out: Vec<Held> = Vec::new();
        // A season in one download has a line for every episode.
        let mut ids: Vec<&str> = q["records"].as_array().into_iter().flatten().filter(|r| is_held_by_name(r)).filter_map(|r| r["downloadId"].as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let found = self
                .get("manualimport", &[("downloadId", id.to_string()), ("filterExistingFiles", "true".into())])
                .await?;
            if let Some(files) = import_files(&found, films, Some(id)) {
                out.push(Held { download_id: id.to_string(), files });
            }
        }
        Ok(out)
    }

    /// The last downloads it picked, the newest first.
    pub(crate) async fn grabs(&self) -> Result<Value> {
        self.get(
            "history",
            &[("page", "1".into()), ("pageSize", "200".into()), ("sortKey", "date".into()), ("sortDirection", "descending".into()), ("eventType", "1".into())],
        )
        .await
    }

    /// The same for a finished download that is no longer in the queue:
    /// Radarr/Sonarr forget them there when their own "Completed Download
    /// Handling" is off. `path` is the file as they see it. Their history
    /// says which film or episodes it was picked for.
    pub async fn held_file(&self, films: bool, path: &str) -> Result<LeftBehind> {
        let found = self.get("manualimport", &[("folder", path.to_string()), ("filterExistingFiles", "true".into())]).await?;
        let Some(file) = found.as_array().filter(|a| a.len() == 1).map(|a| &a[0]) else { return Ok(LeftBehind::Unclear) };
        if import_files(&found, films, None).is_some() {
            return Ok(LeftBehind::Wanted);
        }
        if !is_unknown_title(file) {
            if is_only_no_upgrade(file) {
                let mut file = file.clone();
                file["rejections"] = json!([]);
                let history = self.grabs().await?;
                if let Some(files) = import_files(&json!([file]), films, None).filter(|f| is_newest_pick(&history, films, path, &f[0])) {
                    return Ok(LeftBehind::Newest(Held { download_id: path.to_string(), files }));
                }
            }
            let why: Vec<&str> = file["rejections"].as_array().into_iter().flatten().filter_map(|r| r["reason"].as_str()).collect();
            return Ok(if why.is_empty() { LeftBehind::Unclear } else { LeftBehind::Refused(why.join("; ")) });
        }
        let history = self.grabs().await?;
        let Some((id, episodes)) = grabbed_for(&history, films, path) else { return Ok(LeftBehind::Unclear) };
        let mut ask = json!({ "path": file["path"], "quality": file["quality"], "languages": file["languages"] });
        for k in ["releaseGroup", "indexerFlags", "releaseType"] {
            if !file[k].is_null() {
                ask[k] = file[k].clone();
            }
        }
        ask[if films { "movieId" } else { "seriesId" }] = json!(id);
        // Now that it knows the title, does it want the file?
        let mut answer = self.post("manualimport", &json!([ask])).await?;
        for f in answer.as_array_mut().into_iter().flatten() {
            f[if films { "movie" } else { "series" }] = json!({ "id": id });
            let same = films || f["episodes"].as_array().into_iter().flatten().all(|e| e["id"].as_i64().is_some_and(|e| episodes.contains(&e)));
            if !same {
                return Ok(LeftBehind::Unclear);
            }
        }
        Ok(import_files(&answer, films, None).map_or(LeftBehind::Unclear, |files| LeftBehind::Held(Held { download_id: path.to_string(), files })))
    }

    /// What a file among the downloads was fetched for: the name of its folder
    /// in the library, and its title. `path` may be this server's view of it,
    /// as only the names of the file and its folder count.
    pub async fn fetched_for(&self, films: bool, path: &str) -> Result<Option<(String, String)>> {
        let history = self.grabs().await?;
        let Some((id, _)) = grabbed_for(&history, films, path) else { return Ok(None) };
        let m = self.get(&format!("{}/{id}", if films { "movie" } else { "series" }), &[]).await?;
        let folder = m["path"].as_str().and_then(|p| std::path::Path::new(p.trim_end_matches('/')).file_name()).map(|n| n.to_string_lossy().into_owned());
        let title = m["title"].as_str().unwrap_or_default();
        Ok(folder.map(|f| (f, m["year"].as_i64().filter(|y| *y > 0).map_or_else(|| title.to_string(), |y| format!("{title} ({y})")))))
    }

    /// The Import button, with files whose title the Admin picked.
    pub async fn import_picked(&self, files: Vec<Value>) -> Result<()> {
        self.post("command", &json!({ "name": "ManualImport", "importMode": "move", "files": files })).await.map(|_| ())
    }

    /// Does what the Import button in Radarr/Sonarr does.
    pub async fn import_held(&self, held: &Held) -> Result<()> {
        self.post("command", &json!({ "name": "ManualImport", "importMode": "move", "files": held.files })).await.map(|_| ())
    }

    /// Whether Sonarr has at least one episode of the show.
    /// Turns these seasons on for a show Sonarr has, and searches for them.
    async fn add_seasons(&self, have: &Value, picked: &[i64]) -> Result<()> {
        let id = have["id"].as_i64().ok_or_else(|| anyhow!("no Sonarr id"))?;
        let mut series = have.clone();
        let was_followed = have["monitored"].as_bool() == Some(true);
        let newest = newest_season(have);
        series["monitored"] = json!(true);
        if newest.is_some_and(|n| picked.contains(&n)) && series.get("monitorNewItems").is_some() {
            series["monitorNewItems"] = json!("all");
        }
        if let Some(seasons) = series["seasons"].as_array_mut() {
            for s in seasons {
                let on = s["seasonNumber"].as_i64().is_some_and(|n| picked.contains(&n));
                // A show nobody followed starts again with only what was picked.
                if on || !was_followed {
                    s["monitored"] = json!(on);
                }
            }
        }
        if series != *have {
            self.put(&format!("series/{id}"), &series).await?;
        }
        for n in picked {
            self.post("command", &json!({ "name": "SeasonSearch", "seriesId": id, "seasonNumber": n })).await?;
        }
        Ok(())
    }

    /// Whether anything of the show (or of these seasons) is downloaded.
    pub async fn show_has_files(&self, tvdb_id: i64, seasons: Option<&[i64]>) -> Result<bool> {
        let list = self
            .get("series", &[("tvdbId", tvdb_id.to_string())])
            .await?;
        Ok(list
            .as_array()
            .and_then(|a| a.first())
            .is_some_and(|series| match seasons {
                None => series["statistics"]["episodeFileCount"].as_i64().is_some_and(|n| n > 0),
                Some(picked) => series["seasons"].as_array().into_iter().flatten().any(|s| {
                    s["seasonNumber"].as_i64().is_some_and(|n| picked.contains(&n))
                        && s["statistics"]["episodeFileCount"].as_i64().is_some_and(|n| n > 0)
                }),
            }))
    }
}

/// One season as Sonarr has it.
pub struct ArrSeason {
    pub number: i64,
    pub monitored: bool,
    pub episodes: Option<i64>,
}

fn newest_season(series: &Value) -> Option<i64> {
    series["seasons"].as_array()?.iter().filter_map(|s| s["seasonNumber"].as_i64()).max()
}

/// What Radarr/Sonarr says about a file it was asked to import and left.
#[derive(Debug)]
pub enum LeftBehind {
    /// Only its name is in the way.
    Held(Held),
    /// It holds the old file for the better one, but this is what was picked
    /// last for that film or episode.
    Newest(Held),
    /// Nothing is in the way: the request got lost.
    Wanted,
    /// It doesn't want the file, and says why.
    Refused(String),
    Unclear,
}

/// A name for each import request that no other request has the letters of.
///
/// Radarr/Sonarr drop a request that equals one still waiting, and they
/// compare texts by which characters are in them, not by their order. To them
/// "S03E05...2160p" and "S03E06...2160p" are the same file, so episodes of a
/// season pack got lost. They import as usual when they don't know the name.
fn own_mark() -> String {
    use std::sync::{LazyLock, atomic::{AtomicU64, Ordering}};
    static NEXT: LazyLock<AtomicU64> =
        LazyLock::new(|| AtomicU64::new(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs())));
    mark(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn mark(n: u64) -> String {
    let letters: String = ('A'..='Z').enumerate().filter(|(i, _)| n >> i & 1 == 1).map(|(_, c)| c).collect();
    format!("lunarwave-{letters}")
}

/// A download waiting for someone to press Import.
#[derive(Debug, Clone)]
pub struct Held {
    pub download_id: String,
    /// As the ManualImport command wants them.
    files: Vec<Value>,
}

impl Held {
    /// The files, as Radarr/Sonarr see them.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().filter_map(|f| f["path"].as_str())
    }
}

/// "Found matching series via grab history, but release was matched to series
/// by ID." is the one reason that only needs a yes.
fn is_held_by_name(r: &Value) -> bool {
    r["status"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("completed"))
        && r["statusMessages"].as_array().into_iter().flatten().flat_map(|m| m["messages"].as_array().into_iter().flatten()).any(|m| {
            let m = m.as_str().unwrap_or_default().to_lowercase();
            m.contains("matched to series by id") || m.contains("matched to movie by id")
        })
}

/// The one thing wrong with the file is that its name fits no title.
fn is_unknown_title(f: &Value) -> bool {
    let why: Vec<&Value> = f["rejections"].as_array().into_iter().flatten().collect();
    !why.is_empty() && why.iter().all(|r| r["reason"].as_str().is_some_and(|r| ["unknown series", "unknown movie"].contains(&r.to_lowercase().as_str())))
}

/// The one thing against the file is that the old one counts as better. They
/// judge that by the release's name, which says nothing about what the file is
/// now, and may leave out half of it: "DV.HEVC.REMUX" has HDR10 as well.
fn is_only_no_upgrade(f: &Value) -> bool {
    let why: Vec<&Value> = f["rejections"].as_array().into_iter().flatten().collect();
    !why.is_empty()
        && why.iter().all(|r| {
            let r = r["reason"].as_str().unwrap_or_default().to_lowercase();
            r.starts_with("not a") && r.contains("upgrade for existing")
        })
}

/// Nothing was picked for the same film, or any of the same episodes, after
/// this file. `file` is as `import_files` gives it.
fn is_newest_pick(history: &Value, films: bool, path: &str, file: &Value) -> bool {
    let names = names_of(path);
    let newest = |key: &str, id: &Value| {
        let last = history["records"].as_array().into_iter().flatten().find(|r| r["eventType"] == "grabbed" && !id.is_null() && r[key] == *id);
        last.and_then(|r| r["sourceTitle"].as_str()).map(plain).is_some_and(|t| !t.is_empty() && names.contains(&t))
    };
    if films { newest("movieId", &file["movieId"]) } else { file["episodeIds"].as_array().is_some_and(|e| !e.is_empty() && e.iter().all(|e| newest("episodeId", e))) }
}

fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What the release may be called that a file among the downloads came from.
fn names_of(path: &str) -> [String; 3] {
    let p = std::path::Path::new(path);
    let folder = p.parent().and_then(|d| d.file_name()).unwrap_or_default().to_string_lossy();
    // SABnzbd calls the folder "name.1" when it fetched the same before.
    let first = folder.rsplit_once('.').filter(|(_, n)| n.len() < 3 && n.chars().all(|c| c.is_ascii_digit())).map_or(&*folder, |x| x.0);
    [&*p.file_stem().unwrap_or_default().to_string_lossy(), &folder, first].map(plain)
}

/// The film, or the show and its episodes, that the newest download with
/// this file's or its folder's name was picked for.
pub(crate) fn grabbed_for(history: &Value, films: bool, path: &str) -> Option<(i64, Vec<i64>)> {
    let names = names_of(path);
    let grabs: Vec<&Value> = history["records"]
        .as_array()?
        .iter()
        .filter(|r| r["eventType"] == "grabbed")
        .filter(|r| r["sourceTitle"].as_str().map(plain).is_some_and(|t| !t.is_empty() && names.contains(&t)))
        .collect();
    let title = if films { "movieId" } else { "seriesId" };
    let id = grabs.first()?[title].as_i64()?;
    // Picked for two different titles: no guessing.
    if grabs.iter().any(|r| r[title].as_i64() != Some(id)) {
        return None;
    }
    Some((id, grabs.iter().filter_map(|r| r["episodeId"].as_i64()).collect()))
}

/// The files to import, or None if one of them isn't certain: no film or
/// episode, or a reason against it ("Not an upgrade").
pub(crate) fn import_files(found: &Value, films: bool, download_id: Option<&str>) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for f in found.as_array()? {
        if !f["rejections"].as_array().is_none_or(Vec::is_empty) {
            return None;
        }
        let mut file = json!({ "path": f["path"].as_str()?, "quality": f["quality"], "languages": f["languages"] });
        if let Some(id) = download_id {
            file["downloadId"] = json!(id);
        }
        for k in ["folderName", "releaseGroup", "indexerFlags", "releaseType"] {
            if !f[k].is_null() {
                file[k] = f[k].clone();
            }
        }
        if films {
            file["movieId"] = json!(f["movie"]["id"].as_i64()?);
        } else {
            file["seriesId"] = json!(f["series"]["id"].as_i64()?);
            let episodes: Vec<i64> = f["episodes"].as_array()?.iter().filter_map(|e| e["id"].as_i64()).collect();
            if episodes.is_empty() {
                return None;
            }
            file["episodeIds"] = json!(episodes);
        }
        out.push(file);
    }
    (!out.is_empty()).then_some(out)
}

/// Radarr and Sonarr answer errors as a list of {errorMessage}.
fn error_text(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if let Some(list) = v.as_array() {
        let msgs: Vec<&str> = list
            .iter()
            .filter_map(|e| e["errorMessage"].as_str())
            .collect();
        if !msgs.is_empty() {
            return msgs.join("; ");
        }
    }
    if let Some(m) = v["message"].as_str() {
        return m.to_string();
    }
    body.chars().take(200).collect()
}

/// Adds up a Radarr/Sonarr queue per film or show.
fn queue_progress(q: &Value, films: bool) -> std::collections::HashMap<i64, f64> {
    let mut sums: std::collections::HashMap<i64, (f64, f64)> = Default::default();
    for r in q["records"].as_array().into_iter().flatten() {
        let id = if films { &r["movie"]["tmdbId"] } else { &r["series"]["tvdbId"] };
        let Some(id) = id.as_i64() else { continue };
        let e = sums.entry(id).or_default();
        e.0 += r["size"].as_f64().unwrap_or(0.0);
        e.1 += r["sizeleft"].as_f64().unwrap_or(0.0);
    }
    sums.into_iter()
        .map(|(id, (size, left))| (id, if size > 0.0 { (1.0 - left / size).clamp(0.0, 1.0) } else { 0.0 }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::error_text;

    #[test]
    fn queue_adds_up_per_title() {
        let q = serde_json::json!({ "records": [
            { "movie": { "tmdbId": 5 }, "size": 100.0, "sizeleft": 25.0 },
            { "series": { "tvdbId": 9 }, "size": 100.0, "sizeleft": 100.0 },
            { "series": { "tvdbId": 9 }, "size": 100.0, "sizeleft": 0.0 },
            { "size": 3.0, "sizeleft": 1.0 }
        ]});
        assert_eq!(super::queue_progress(&q, true), [(5, 0.75)].into());
        assert_eq!(super::queue_progress(&q, false), [(9, 0.5)].into());
    }

    /// Fury (2014): "DV.HEVC.REMUX" scored below the old file's name.
    #[test]
    fn the_newest_pick_wins_over_a_better_name() {
        use serde_json::json;
        let why = |r: &[&str]| super::is_only_no_upgrade(&json!({ "rejections": r.iter().map(|r| json!({ "reason": r })).collect::<Vec<_>>() }));
        let score = "Not a Custom Format upgrade for existing movie file(s). New: [DV without HDR10 fallback] (0) do not improve on Existing: [Dolby Only, HDR10] (100)";
        assert!(why(&[score]) && why(&["Not an upgrade for existing episode file(s)", "Not a quality revision upgrade for existing movie file(s)"]));
        assert!(!why(&[]) && !why(&["Sample"]) && !why(&[score, "Not enough free space"]));

        let grab = |title: &str, movie: i64, episode: i64| json!({ "eventType": "grabbed", "sourceTitle": title, "movieId": movie, "episodeId": episode });
        let history = json!({ "records": [grab("Other 2014", 9, 90), grab("Fury.2014.DV-B", 5, 51), grab("Fury.2014.DV-B", 5, 50), grab("Fury.2014.HDR-A", 5, 50)] });
        let film = json!({ "movieId": 5 });
        assert!(super::is_newest_pick(&history, true, "/downloads/Fury.2014.DV-B.1/x.mkv", &film));
        assert!(!super::is_newest_pick(&history, true, "/downloads/Fury.2014.HDR-A/x.mkv", &film));
        assert!(!super::is_newest_pick(&history, true, "/downloads/Fury.2014.DV-B/x.mkv", &json!({ "movieId": 6 })));
        let both = json!({ "episodeIds": [50, 51] });
        assert!(super::is_newest_pick(&history, false, "/downloads/Fury.2014.DV-B/x.mkv", &both));
        assert!(!super::is_newest_pick(&history, false, "/downloads/Fury.2014.DV-B/x.mkv", &json!({ "episodeIds": [50, 52] })));
    }

    /// Told apart by which characters are in it, as Radarr/Sonarr do.
    #[test]
    fn every_import_request_has_its_own_letters() {
        let set = |s: String| s.chars().collect::<std::collections::BTreeSet<_>>();
        let marks: std::collections::HashSet<_> = (1_798_000_000..1_798_005_000).map(|n| set(super::mark(n))).collect();
        assert_eq!(marks.len(), 5000);
        assert_ne!(set(super::own_mark()), set(super::own_mark()));
    }

    #[test]
    fn only_name_trouble_is_imported() {
        use serde_json::json;
        let held = |status: &str, why: &str| super::is_held_by_name(&json!({ "status": status, "statusMessages": [{ "title": "x", "messages": [why] }] }));
        let by_id = "Found matching series via grab history, but release was matched to series by ID. Automatic import is not possible. See the FAQ for details.";
        assert!(held("completed", by_id));
        assert!(held("completed", "Found matching movie via grab history, but release was matched to movie by ID. Manual Import required."));
        assert!(!held("downloading", by_id));
        assert!(!held("completed", "Not an upgrade for existing episode file(s)"));

        let file = |rejections: serde_json::Value, episodes: serde_json::Value| json!([{ "path": "/downloads/tv/a/a.mkv", "series": { "id": 4 }, "episodes": episodes,
            "quality": { "quality": { "id": 3 } }, "languages": [{ "id": 1 }], "releaseGroup": "g", "rejections": rejections }]);
        assert_eq!(
            super::import_files(&file(json!([]), json!([{ "id": 40 }])), false, Some("SAB1")),
            Some(vec![json!({ "path": "/downloads/tv/a/a.mkv", "seriesId": 4, "episodeIds": [40], "quality": { "quality": { "id": 3 } },
                "languages": [{ "id": 1 }], "releaseGroup": "g", "downloadId": "SAB1" })])
        );
        assert_eq!(super::import_files(&file(json!([{ "reason": "Not an upgrade" }]), json!([{ "id": 40 }])), false, Some("SAB1")), None);
        assert_eq!(super::import_files(&file(json!([]), json!([])), false, Some("SAB1")), None);
        assert_eq!(super::import_files(&json!([]), false, Some("SAB1")), None);
    }

    #[test]
    fn history_says_what_a_file_is() {
        use serde_json::json;
        let grab = |title: &str, series: i64, episode: i64| json!({ "eventType": "grabbed", "sourceTitle": title, "seriesId": series, "episodeId": episode });
        let path = "/downloads/tv/stone.s01e01.web-g/abc.mkv";
        let h = json!({ "records": [grab("Other.S01E01", 7, 70), grab("Stone S01E01 WEB-G", 4, 40), { "eventType": "downloadFailed", "sourceTitle": "stone.s01e01.web-g", "seriesId": 9 }] });
        assert_eq!(super::grabbed_for(&h, false, path), Some((4, vec![40])));
        assert_eq!(super::grabbed_for(&h, false, "/downloads/tv/x/x.mkv"), None);
        let two = json!({ "records": [grab("stone.s01e01.web-g", 4, 40), grab("stone.s01e01.web-g", 5, 50)] });
        assert_eq!(super::grabbed_for(&two, false, path), None);
        let why = |r: &[&str]| super::is_unknown_title(&json!({ "rejections": r.iter().map(|r| json!({ "reason": r })).collect::<Vec<_>>() }));
        assert!(why(&["Unknown Series"]) && why(&["Unknown Movie"]));
        assert!(!why(&[]) && !why(&["Sample"]) && !why(&["Unknown Series", "Sample"]));
    }

    /// A film or show Radarr/Sonarr has without a file is watched over and
    /// searched for again, instead of only being called "sent".
    #[tokio::test]
    async fn asks_again_for_what_has_no_file() {
        use axum::{Json, Router, extract::State, http::{Method, Uri}};
        use serde_json::{Value, json};
        use std::sync::{Arc, Mutex};
        type Asked = Arc<Mutex<Vec<(String, Value)>>>;
        async fn answer(State(asked): State<Asked>, m: Method, uri: Uri, body: String) -> Json<Value> {
            if m != Method::GET {
                asked.lock().unwrap().push((format!("{m} {}", uri.path()), serde_json::from_str(&body).unwrap()));
            }
            Json(match (uri.path(), uri.query().unwrap_or("")) {
                ("/api/v3/movie", "tmdbId=1") => json!([{ "id": 7, "hasFile": false, "monitored": false }]),
                ("/api/v3/movie", _) => json!([{ "id": 8, "hasFile": true, "monitored": false }]),
                ("/api/v3/series", _) => json!([{ "id": 9, "monitored": true, "statistics": { "episodeFileCount": 0 },
                    "seasons": [{ "seasonNumber": 0, "monitored": false }, { "seasonNumber": 1, "monitored": false }] }]),
                _ => json!([]),
            })
        }
        let asked = Asked::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let app = Router::new().fallback(answer).with_state(asked.clone());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let arr = super::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None });
        arr.add_movie(1).await.unwrap();
        arr.add_movie(2).await.unwrap();
        arr.add_show(3, None).await.unwrap();
        let asked = asked.lock().unwrap();
        assert_eq!(asked.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["PUT /api/v3/movie/7", "POST /api/v3/command", "PUT /api/v3/series/9", "POST /api/v3/command"]);
        assert_eq!(asked[0].1["monitored"], true);
        assert_eq!(asked[1].1, json!({ "name": "MoviesSearch", "movieIds": [7] }));
        assert_eq!(asked[2].1["seasons"], json!([{ "seasonNumber": 0, "monitored": false }, { "seasonNumber": 1, "monitored": true }]));
        assert_eq!(asked[3].1, json!({ "name": "SeriesSearch", "seriesId": 9 }));
    }

    #[test]
    fn reads_arr_errors() {
        assert_eq!(
            error_text(
                r#"[{"propertyName":"TmdbId","errorMessage":"This movie has already been added"}]"#
            ),
            "This movie has already been added"
        );
        assert_eq!(error_text(r#"{"message":"Unauthorized"}"#), "Unauthorized");
    }
}
