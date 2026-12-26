use super::*;

fn v(words: usize, language: &str, film: Option<f64>, making: usize) -> Voice {
    Voice { words, language: language.into(), film, making, anywhere: None }
}

#[test]
fn the_words_tell_which_is_the_commentary() {
    let film = v(400, "en", Some(0.55), 1);
    let talk = v(520, "en", Some(0.03), 20);
    assert_eq!(decide([&film, &talk], Some(0.03)), Verdict::Commentary(1));
    assert_eq!(decide([&talk, &film], Some(0.03)), Verdict::Commentary(0));
    // Another mix of the film, also when the subtitles say little about it.
    assert_eq!(decide([&film, &film], None), Verdict::Same);
    let odd = v(400, "en", Some(0.15), 0);
    assert_eq!(decide([&odd, &odd], Some(0.6)), Verdict::Same);
}

#[test]
fn a_file_is_left_alone_when_it_is_not_plain() {
    let film = v(400, "en", Some(0.55), 1);
    // Music only, or hardly a word.
    assert_eq!(decide([&film, &v(12, "en", Some(0.0), 0)], None), Verdict::Unclear);
    // In between: a bad recording of the film, perhaps.
    assert_eq!(decide([&film, &v(400, "en", Some(0.18), 2)], Some(0.2)), Verdict::Unclear);
    // Two languages, neither a commentary.
    assert_eq!(decide([&film, &v(400, "de", None, 0)], None), Verdict::Languages);
    // Nothing to go by.
    assert_eq!(decide([&v(400, "en", None, 1), &v(400, "en", None, 2)], Some(0.03)), Verdict::Unclear);
}

#[test]
fn without_subtitles_talk_about_the_film_gives_it_away() {
    let talk = v(500, "en", None, 14);
    assert_eq!(decide([&v(300, "en", None, 1), &talk], Some(0.02)), Verdict::Commentary(1));
    assert_eq!(decide([&talk, &v(300, "de", None, 0)], None), Verdict::Commentary(0));
    // A film about film people: both talk about it.
    assert_eq!(decide([&v(300, "en", None, 8), &talk], Some(0.02)), Verdict::Unclear);
    // And its own lines are still the film.
    let on_set = v(300, "en", Some(0.5), 12);
    assert_eq!(decide([&on_set, &v(500, "en", Some(0.02), 9)], Some(0.02)), Verdict::Commentary(1));
}

#[test]
fn a_track_that_is_all_there_is() {
    assert_eq!(alone(&v(500, "en", Some(0.02), 10)), Alone::NotTheFilm);
    assert_eq!(alone(&v(500, "en", Some(0.10), 10)), Alone::Fine);
    assert_eq!(alone(&v(500, "de", None, 0)), Alone::Fine);
    assert_eq!(alone(&v(60, "en", Some(0.0), 0)), Alone::Fine);
    let late = Voice { anywhere: Some(0.4), ..v(300, "en", Some(0.04), 0) };
    assert_eq!(alone(&late), Alone::SubtitlesOff);
    let talk = Voice { anywhere: Some(0.01), ..v(500, "en", Some(0.02), 10) };
    assert_eq!(alone(&talk), Alone::NotTheFilm);
}

#[test]
fn words_and_pairs() {
    assert_eq!(words("<i>Don\u{2019}t</i> go, Åsa!\nNow..."), ["dont", "go", "åsa", "now"]);
    let a = words("we have to go back to the island before dark");
    assert_eq!(shared(&a, &a), (9, 9));
    // The same pair counts once for each time it is said.
    assert_eq!(shared(&words("go go go go"), &words("go go")), (1, 3));
    assert_eq!(shared(&a, &words("that shot was hard to light")), (0, 9));
    assert_eq!(shared(&[], &a), (0, 0));
}

#[test]
fn listens_where_something_is_said() {
    let cue = |s: i64, text: &str| Cue { start: s * 1000, end: s * 1000 + 2000, text: text.into() };
    let mut cues = vec![cue(700, "one two three"), cue(702, "four five six"), cue(1400, "one")];
    cues.extend((0..5).map(|i| cue(2000 + i * 3, "seven words are in this line here")));
    let l = Lines { cues, language: "en" };
    let at = places(6000.0, Some(&l), 4);
    assert_eq!(at.len(), 4);
    assert_eq!(at[0], 699.5);
    assert_eq!(at[1], 1999.5);
    assert_eq!(lines_in(&l, at[0]).len(), 6);
    assert_eq!(lines_in(&l, at[1]).len(), 35);
    // Quiet parts and films without subtitles: evenly spread, inside the film.
    for at in [places(6000.0, None, 8), places(60.0, None, 8)] {
        assert!(at.windows(2).all(|w| w[0] < w[1]) && at.iter().all(|a| *a >= 0.0));
    }
    assert!(places(60.0, None, 8).iter().all(|a| a + PIECE <= 60.0));
    assert_eq!(places(0.0, None, 8), [0.0]);
}

#[test]
fn reads_what_the_recognizer_writes() {
    let out = "{\"lang\": \"en\", \"text\": \" Get down, now.\", \"tokens\":[\" Get\"], \"words\": []}\n{\"lang\": \"cy\", \"text\": \"\"}\n";
    let said = read_said(out);
    assert_eq!(said.len(), 2);
    let h = heard(said);
    assert_eq!(h.language, "en");
    assert_eq!(h.pieces, [vec!["get", "down", "now"], vec![]]);
}
