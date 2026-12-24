//! The age limit of a kids profile outside the library: Discover, search,
//! requests and Live TV.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use crate::AppState;
use crate::error::ApiError;
use crate::tmdb::Found;

/// Someone's age limit, if they have one.
pub async fn limit(s: &AppState, user_id: i64) -> Result<Option<i64>, sqlx::Error> {
    Ok(sqlx::query_scalar::<_, Option<i64>>("SELECT max_age FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&s.db)
        .await?
        .flatten())
}

type Known = HashMap<(&'static str, i64), (Instant, Option<i64>)>;
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);

/// The age TMDB's rating of a film or show means, picked the same way as
/// for the library. None: it has no rating. Remembered for a day.
async fn age_of(s: &AppState, kind: &'static str, tmdb_id: i64) -> anyhow::Result<Option<i64>> {
    const DAY: Duration = Duration::from_secs(24 * 3600);
    if let Some((at, age)) = KNOWN.lock().unwrap().get(&(kind, tmdb_id)) {
        if at.elapsed() < DAY {
            return Ok(*age);
        }
    }
    let tmdb = s.tmdb.as_ref().ok_or_else(|| anyhow::anyhow!("no TMDB key"))?;
    let ratings = if kind == "movie" { tmdb.movie_ratings(tmdb_id).await? } else { tmdb.show_ratings(tmdb_id).await? };
    let age = crate::extras::pick_rating(&ratings).map(|r| r.1);
    let mut known = KNOWN.lock().unwrap();
    if known.len() > 20_000 {
        known.retain(|_, (at, _)| at.elapsed() < DAY);
    }
    known.insert((kind, tmdb_id), (Instant::now(), age));
    Ok(age)
}

/// Is this film or show for someone up to `max`? As in the library: not
/// when it has no rating, nor when TMDB doesn't answer.
pub async fn fits(s: &AppState, kind: &'static str, tmdb_id: i64, max: i64) -> bool {
    match age_of(s, kind, tmdb_id).await {
        Ok(age) => age.is_some_and(|a| a <= max),
        Err(e) => {
            tracing::debug!("age rating of {kind} {tmdb_id}: {e:#}");
            false
        }
    }
}

/// Only what [fits], in the same order.
pub async fn only(s: &AppState, found: Vec<Found>, max: Option<i64>) -> Vec<Found> {
    let Some(max) = max else { return found };
    futures_util::stream::iter(found)
        .map(|f| async move { fits(s, f.kind, f.tmdb_id, max).await.then_some(f) })
        .buffered(8)
        .filter_map(std::future::ready)
        .collect()
        .await
}

pub async fn check_request(s: &AppState, user_id: i64, kind: &'static str, tmdb_id: i64) -> Result<(), ApiError> {
    match limit(s, user_id).await? {
        Some(max) if !fits(s, kind, tmdb_id, max).await => {
            Err(ApiError::BadRequest("that one is above your age limit. Ask a grown-up to request it".into()))
        }
        _ => Ok(()),
    }
}

// ---------- Live TV ----------

/// From this age on, a profile sees ordinary channels too.
const TEEN: i64 = 15;

fn words(t: &str) -> Vec<String> {
    t.to_lowercase()
        .replace('+', " plus ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Channels carry no age rating, only a name and the provider's group. So a
/// child gets the children's channels, a teenager all but the adult ones.
pub fn channel_fits(group: Option<&str>, name: &str, max: i64) -> bool {
    const ADULT: [&str; 13] = [
        "xxx", "adult", "adults", "porn", "porno", "erotic", "erotik", "erotica", "playboy", "hustler", "brazzers", "vuxen", "redlight",
    ];
    // Whole words, in Swedish, English and what most groups are called.
    const CHILDREN: [&str; 37] = [
        "kids", "kid", "kidz", "barn", "børn", "barne", "barnkanalen", "barnkanal", "children", "childrens", "kinder", "junior", "jr", "toons",
        "cartoon", "cartoons", "cartoonito", "boomerang", "nick", "nickelodeon", "nicktoons", "nickjr", "babytv", "baby", "cbeebies",
        "cbbc", "kika", "duck", "ducktv", "minimax", "jimjam", "pbskids", "gulli", "tiji", "lastenohjelmat", "lapset", "ramasjang",
    ];
    let (g, n) = (words(group.unwrap_or_default()), words(name));
    let any = |list: &[&str]| g.iter().chain(&n).any(|w| list.contains(&w.as_str()));
    // "18+" is for adults, "PPV 18" only a number; Disney Channel is for
    // children, Disney+ mostly shows sport.
    let plus = |w: &str, yes: bool| {
        [&g, &n].iter().any(|l| l.iter().enumerate().any(|(i, x)| x == w && l.get(i + 1).is_some_and(|y| y == "plus") == yes))
    };
    if any(&ADULT) || plus("18", true) {
        return false;
    }
    max >= TEEN || any(&CHILDREN) || plus("disney", false)
}

/// May this person open this channel?
pub async fn may_watch(s: &AppState, max: i64, channel: i64) -> Result<bool, sqlx::Error> {
    let row: Option<(Option<String>, String)> =
        sqlx::query_as("SELECT group_name, name FROM channels WHERE id = ?").bind(channel).fetch_optional(&s.db).await?;
    Ok(row.is_some_and(|(g, n)| channel_fits(g.as_deref(), &n, max)))
}

#[cfg(test)]
mod tests {
    use super::channel_fits;

    #[test]
    fn channels_for_children() {
        for (g, n) in [
            ("SE | Barn", "SVT Barn HD"),
            ("SWEDEN", "SE: Disney Channel FHD"),
            ("UK KIDS", "CBeebies"),
            ("Sweden", "SE| Nick Jr."),
            ("Sverige", "Cartoon Network"),
            ("SE | General", "SE: Disney Jr."),
            ("SE | 24/7", "SE: Netflix Barn 1"),
        ] {
            assert!(channel_fits(Some(g), n, 7), "{g} {n}");
        }
        for (g, n) in [
            ("SE | Film", "C More Hits"),
            ("SE | Disney+ LALIGA", "SE: Disney + Spanish Laliga PPV 01"),
            ("SE | Disney+", "SE: Disney+ PPV 02"),
            ("Sverige", "TV4"),
            ("Sverige", "Barnaby Channel"),
            ("XXX", "Kids of Sin"),
            ("For Adults", "Cartoon Nights"),
        ] {
            assert!(!channel_fits(Some(g), n, 7), "{g} {n}");
        }
        assert!(channel_fits(Some("Sverige"), "TV4", 15));
        assert!(!channel_fits(Some("VIP | XXX"), "Hustler HD", 18));
        assert!(channel_fits(Some("SE | DAZN"), "SE: DAZN PPV 18", 16));
        assert!(!channel_fits(Some("18+"), "Late", 16));
    }
}
