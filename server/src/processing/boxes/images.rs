//! Boxes for pictures, comics, books and PDFs.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use super::super::run_ffmpeg;
use super::audio::own_file;
use super::files::{Go, Run, Set, name_of, unpack};
use super::{script, text};

/// What the Image Builder has been told so far, as ImageMagick's arguments.
#[derive(Default)]
pub struct Builder {
    args: Vec<String>,
    ext: Option<String>,
}

const IMAGES: &[&str] = super::IMAGE_EXTENSIONS;

fn ext_of(p: &Path) -> String {
    p.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// ImageMagick reads "x:y" and "@file" its own way, so it is told what kind
/// of file it is, and only pictures are let in.
fn named(p: &Path) -> anyhow::Result<String> {
    let e = ext_of(p);
    ensure!(IMAGES.contains(&e.as_str()), "{} isn't a picture", name_of(p));
    let kind = match e.as_str() {
        "jpg" => "jpeg",
        "tif" => "tiff",
        "heif" => "heic",
        e => e,
    };
    Ok(format!("{kind}:{}", p.display()))
}

async fn convert(r: &mut Run<'_>, from: &Path, args: &[String], to: &Path) -> anyhow::Result<()> {
    let mut a = vec![named(from)?];
    a.extend(args.iter().cloned());
    a.push(named(to)?);
    script::tool("convert", &a, 1800, r).await?;
    // Several pictures from one file (an animated GIF as JPG) get numbers.
    if !to.exists() {
        let first = to.with_file_name(format!("{}-0.{}", to.file_stem().unwrap_or_default().to_string_lossy(), ext_of(to)));
        tokio::fs::rename(first, to).await.context("no picture came out")?;
    }
    Ok(())
}

/// Width and height the way it is seen: a photo on its side counts turned.
async fn size(r: &mut Run<'_>, p: &Path) -> anyhow::Result<(u32, u32)> {
    let first = format!("{}[0]", named(p)?);
    let out = script::tool("identify", &["-format".into(), "%w %h %[orientation]\n".into(), first], 120, r).await?;
    let l = out.lines().find(|l| l.split(' ').count() >= 2).context("the picture couldn't be read")?;
    let w: Vec<&str> = l.split(' ').collect();
    let (a, b): (u32, u32) = (w[0].parse()?, w[1].parse()?);
    let turned = w.get(2).is_some_and(|o| ["LeftTop", "RightTop", "RightBottom", "LeftBottom"].contains(o));
    Ok(if turned { (b, a) } else { (a, b) })
}

fn resize(b: &Set<'_, '_>) -> anyhow::Result<Vec<String>> {
    let (w, h) = (b.int("width", 0), b.int("height", 0));
    ensure!(w + h > 0, "the box has no size filled in");
    ensure!(w <= 20000 && h <= 20000, "that is too big");
    let n = |x: u32| if x > 0 { x.to_string() } else { String::new() };
    let g = format!("{}x{}", n(w), n(h));
    let small = if b.yes("only_smaller") { ">" } else { "" };
    Ok(match b.text("fit").as_str() {
        "fill" => vec!["-resize".into(), format!("{g}!")],
        "cover" if w > 0 && h > 0 => vec!["-resize".into(), format!("{g}^{small}"), "-gravity".into(), "center".into(), "-extent".into(), g, "-gravity".into(), "none".into()],
        _ => vec!["-resize".into(), format!("{g}{small}")],
    })
}

/// The changes a box means, for the builder and for the boxes on their own.
fn change(b: &Set<'_, '_>, what: &str) -> anyhow::Result<Vec<String>> {
    let s = |x: &[&str]| x.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    Ok(match what {
        "auto_orient" => s(&["-auto-orient"]),
        "crop" => {
            let n = |k: &str| b.int(k, 0);
            ensure!(n("width") > 0 && n("height") > 0, "the box has no size filled in");
            vec!["-crop".into(), format!("{}x{}+{}+{}", n("width"), n("height"), n("left"), n("top")), "+repage".into()]
        }
        "flip" => s(&["-auto-orient", if b.text("flip") == "v" { "-flip" } else { "-flop" }]),
        "resize" => [s(&["-auto-orient"]), resize(b)?].concat(),
        "rotate" => s(&["-auto-orient", "-rotate", &b.int("degrees", 90).to_string()]),
        "trim" => s(&["-fuzz", &format!("{}%", b.int("tolerance", 5).min(90)), "-trim", "+repage", "+fuzz"]),
        // Turned first, or the photo would lie on its side after.
        "remove_metadata" => s(&["-auto-orient", "+profile", "!icc,*", "+set", "comment"]),
        "format" => {
            let mut a = s(&["-quality", &b.int("image_quality", 85).clamp(1, 100).to_string()]);
            if matches!(b.text("image_format").as_str(), "jpg" | "bmp") {
                // These can't be see-through.
                a.extend(s(&["-background", "white", "-alpha", "remove", "-alpha", "off"]));
            }
            a
        }
        other => bail!("nothing knows how to {other} a picture"),
    })
}

async fn make(r: &mut Run<'_>, args: &[String], ext: Option<String>) -> anyhow::Result<()> {
    let ext = ext.unwrap_or_else(|| ext_of(&r.work));
    let (from, out) = (r.work.clone(), r.fresh(&ext).await?);
    convert(r, &from, args, &out).await?;
    r.set_work(out).await;
    Ok(())
}

/// Makes what the Image Builder has been told. True if there was anything.
pub(super) async fn finish(r: &mut Run<'_>) -> anyhow::Result<bool> {
    let Some(b) = r.picture.take() else { return Ok(false) };
    let ext = b.ext.filter(|e| *e != ext_of(&r.work));
    if b.args.is_empty() && ext.is_none() {
        return Ok(false);
    }
    if r.would("change the picture".into()) {
        return Ok(true);
    }
    make(r, &b.args, ext).await?;
    Ok(true)
}

/// A comic's pages in order, unpacked.
async fn pages(r: &mut Run<'_>) -> anyhow::Result<(PathBuf, Vec<PathBuf>)> {
    let d = r.fresh_named("pages").await?;
    tokio::fs::create_dir_all(&d).await?;
    let from = r.work.clone();
    if ext_of(&from) == "pdf" {
        script::tool("pdftoppm", &["-jpeg".into(), "-r".into(), "200".into(), from.display().to_string(), d.join("page").display().to_string()], 6 * 3600, r).await?;
    } else {
        unpack(&from, &d, r).await?;
    }
    let mut p: Vec<PathBuf> = walkdir::WalkDir::new(&d).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).filter(|p| IMAGES.contains(&ext_of(p).as_str())).collect();
    let digits = regex::Regex::new(r"\d+").expect("a pattern");
    p.sort_by_cached_key(|p| digits.replace_all(&p.to_string_lossy().to_lowercase(), |c: &regex::Captures| format!("{:0>8}", &c[0])).to_string());
    ensure!(!p.is_empty(), "there are no pages in it");
    Ok((d, p))
}

/// Packs what is in a folder. Zip and 7z are the only ones made.
async fn pack(r: &mut Run<'_>, d: &Path, ext: &str) -> anyhow::Result<PathBuf> {
    let out = r.fresh(ext).await?;
    // "/." is what is in it, not the folder itself.
    script::tool("7z", &["a".into(), if ext == "cb7" { "-t7z" } else { "-tzip" }.into(), "-y".into(), "-bd".into(), out.display().to_string(), format!("{}/.", d.display())], 6 * 3600, r).await?;
    Ok(out)
}

/// A PDF with a JPEG on each page. Ubuntu's ImageMagick may not make PDFs.
fn pdf(pages: &[(PathBuf, u32, u32)], to: &Path) -> anyhow::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(to)?);
    let (mut at, mut places) = (0usize, Vec::new());
    let mut put = |b: &[u8], new: bool| -> std::io::Result<()> {
        if new {
            places.push(at);
        }
        at += b.len();
        f.write_all(b)
    };
    put(b"%PDF-1.4\n", false)?;
    put(b"1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n", true)?;
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 3)).collect();
    put(format!("2 0 obj\n<</Type/Pages/Count {}/Kids[{kids}]>>\nendobj\n", pages.len()).as_bytes(), true)?;
    for (i, (p, w, h)) in pages.iter().enumerate() {
        let n = 3 + i * 3;
        // 150 dots an inch.
        let (pw, ph) = (f64::from(*w) * 0.48, f64::from(*h) * 0.48);
        put(format!("{n} 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 {pw:.2} {ph:.2}]/Contents {} 0 R/Resources<</XObject<</I {} 0 R>>>>>>\nendobj\n", n + 1, n + 2).as_bytes(), true)?;
        let draw = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /I Do Q");
        put(format!("{} 0 obj\n<</Length {}>>\nstream\n{draw}\nendstream\nendobj\n", n + 1, draw.len()).as_bytes(), true)?;
        let jpg = std::fs::read(p)?;
        put(format!("{} 0 obj\n<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>\nstream\n", n + 2, jpg.len()).as_bytes(), true)?;
        put(&jpg, false)?;
        put(b"\nendstream\nendobj\n", false)?;
    }
    let mut end = format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1);
    places.iter().for_each(|p| end += &format!("{p:010} 00000 n \n"));
    end += &format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{at}\n%%EOF\n", places.len() + 1);
    f.write_all(end.as_bytes())?;
    f.flush()?;
    Ok(())
}

/// "Series 012 (2019) - Title" as ComicInfo.xml.
fn comic_info(stem: &str, pages: usize) -> String {
    let year = regex::Regex::new(r"\((\d{4})\)").expect("a pattern");
    let number = regex::Regex::new(r"^(.*?)[ _]+(?:#|v|vol\.? ?|ch\.? ?)?(\d+(?:\.\d+)?)\b\s*(?:-\s*(.*))?$").expect("a pattern");
    let y = year.captures(stem).map(|c| c[1].to_string());
    // What is in brackets is about the scan.
    let bare = regex::Regex::new(r"\s*[\(\[][^)\]]*[\)\]]").expect("a pattern").replace_all(stem, "").trim().to_string();
    let (series, n, title) = match number.captures(&bare) {
        Some(c) => (c[1].trim().trim_end_matches('-').trim().to_string(), c[2].trim_start_matches('0').to_string(), c.get(3).map(|t| t.as_str().to_string())),
        None => (bare, String::new(), None),
    };
    let tag = |t: &str, v: &str| if v.is_empty() { String::new() } else { format!("  <{t}>{}</{t}>\n", text::escape_xml(v)) };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n{}{}{}{}{}</ComicInfo>\n",
        tag("Title", title.as_deref().unwrap_or_default()),
        tag("Series", &series),
        tag("Number", &n),
        tag("Year", y.as_deref().unwrap_or_default()),
        tag("PageCount", &pages.to_string())
    )
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let kind = b.m.kind.clone();
    if kind == "ib_executor" {
        let any = finish(b.r).await?;
        return Ok(Go::Out(usize::from(!any)));
    }
    if let Some(what) = kind.strip_prefix("ib_") {
        named(&b.r.work)?;
        let more = if what == "start" { Vec::new() } else { change(b, what)? };
        let ext = (what == "format").then(|| b.text("image_format"));
        let p = b.r.picture.get_or_insert_default();
        if what == "start" {
            *p = Builder::default();
        }
        p.args.extend(more);
        p.ext = ext.or(p.ext.take());
        return next;
    }
    finish(b.r).await?;
    let work = b.r.work.clone();
    match kind.as_str() {
        "is_image" => {
            let yes = IMAGES.contains(&ext_of(&work).as_str()) && size(b.r, &work).await.is_ok();
            return b.yn(yes);
        }
        "image_is_landscape" | "image_is_portrait" | "pixel_check" => {
            let (w, h) = size(b.r, &work).await?;
            return b.yn(match kind.as_str() {
                "image_is_landscape" => w > h,
                "image_is_portrait" => h > w,
                _ => f64::from(w) * f64::from(h) > b.num("pixels").unwrap_or(0.0),
            });
        }
        "auto_crop_image" => {
            named(&work)?;
            let args = change(b, "trim")?;
            if b.r.would("cut off the borders".into()) {
                return next;
            }
            let old = size(b.r, &work).await?;
            let out = b.r.fresh(&ext_of(&work)).await?;
            convert(b.r, &work, &args, &out).await?;
            let new = size(b.r, &out).await?;
            // One colour all over leaves next to nothing.
            if new == old || new.0 * 10 < old.0 || new.1 * 10 < old.1 {
                b.r.plan.changes.pop();
                let _ = tokio::fs::remove_file(out).await;
                return Ok(Go::Out(1));
            }
            b.r.set_work(out).await;
        }
        "image_convert" => {
            named(&work)?;
            let to = b.text("image_format");
            let same = |e: &str| if e == "jpeg" { "jpg".to_string() } else { e.to_string() };
            if same(&ext_of(&work)) == to {
                return Ok(Go::Out(1));
            }
            let args = change(b, "format")?;
            if !b.r.would(format!("picture {} → {}", ext_of(&work).to_uppercase(), to.to_uppercase())) {
                make(b.r, &args, Some(to)).await?;
            }
        }
        "image_flip" | "image_resizer" | "image_rotate" => {
            named(&work)?;
            let what = kind.trim_start_matches("image_").trim_end_matches('r');
            let args = change(b, what)?;
            if !b.r.would(format!("{what} the picture")) {
                make(b.r, &args, None).await?;
            }
        }
        "image_to_video" => {
            named(&work)?;
            let long = b.num("seconds").unwrap_or(5.0).clamp(0.1, 3600.0);
            if b.r.would(format!("make a video of {long} seconds")) {
                return next;
            }
            // Through PNG: ffmpeg doesn't read every kind of picture.
            let png = b.r.fresh_named("picture.png").await?;
            if super::installed("convert") {
                convert(b.r, &work, &["-auto-orient".into()], &png).await?;
            } else {
                script::tool("ffmpeg", &["-y", "-v", "error", "-i", &work.to_string_lossy(), &png.to_string_lossy()].map(String::from), 600, b.r).await?;
            }
            let out = b.r.fresh("mp4").await?;
            let a = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-loop", "1", "-framerate", "25", "-i", &png.to_string_lossy(), "-t", &format!("{long}"), "-vf", "scale='min(3840,iw)':-2,crop=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p", "-c:v", "libx264", "-preset", "fast", "-crf", "20", &out.to_string_lossy()].map(String::from);
            run_ffmpeg(b.r.s, b.r.job.id, &a, long, 25.0, b.r.log).await?;
            let _ = tokio::fs::remove_file(png).await;
            b.r.set_work(out).await;
        }
        "set_photo_date" => {
            let d = b.text("date");
            let find = regex::Regex::new(r"^(\d{4})[-:](\d\d)[-:](\d\d)(?:[ T](\d\d):(\d\d)(?::(\d\d))?)?").expect("a pattern");
            let c = find.captures(&d).context("write the date as 2024-07-01 12:00:00")?;
            let n = |i: usize, or: &str| c.get(i).map_or(or.to_string(), |m| m.as_str().to_string());
            let when = format!("{}:{}:{} {}:{}:{}", n(1, ""), n(2, ""), n(3, ""), n(4, "12"), n(5, "00"), n(6, "00"));
            if b.r.would(format!("photo taken {d}")) {
                return next;
            }
            let out = b.r.fresh(&ext_of(&work)).await?;
            script::tool("exiftool", &["-q".into(), format!("-AllDates={when}"), "-o".into(), out.display().to_string(), work.display().to_string()], 600, b.r).await?;
            b.r.set_work(out).await;
        }
        // ---------- comics, books and PDFs ----------
        "comic_converter" => {
            let to = b.text("comic_format");
            if ext_of(&work) == to {
                return Ok(Go::Out(1));
            }
            if b.r.would(format!("comic {} → {}", ext_of(&work).to_uppercase(), to.to_uppercase())) {
                return next;
            }
            let (d, p) = pages(b.r).await?;
            let out = if to == "pdf" {
                let mut one = Vec::new();
                for (i, f) in p.iter().enumerate() {
                    b.r.stopped()?;
                    let j = d.join(format!("lunarwave-{i:05}.jpg"));
                    convert(b.r, f, &["-auto-orient", "-background", "white", "-alpha", "remove", "-colorspace", "sRGB", "-type", "TrueColor", "-quality", "90"].map(String::from), &j).await?;
                    let (w, h) = size(b.r, &j).await?;
                    one.push((j, w, h));
                }
                let out = b.r.fresh("pdf").await?;
                let to = out.clone();
                tokio::task::spawn_blocking(move || pdf(&one, &to)).await??;
                out
            } else {
                pack(b.r, &d, &to).await?
            };
            let _ = tokio::fs::remove_dir_all(d).await;
            b.r.set_work(out).await;
        }
        "comic_extractor" => {
            let to = if b.text("folder").is_empty() { b.r.orig.with_extension("") } else { b.path("folder")? };
            b.r.allowed(&to).await?;
            if b.r.would(format!("unpack the pages to {}", to.display())) {
                return next;
            }
            let (d, p) = pages(b.r).await?;
            tokio::fs::create_dir_all(&to).await?;
            for f in p {
                b.r.save_beside(&f, &to.join(name_of(&f))).await?;
            }
            let _ = tokio::fs::remove_dir_all(d).await;
        }
        "create_comic_info" => {
            let e = ext_of(&work);
            ensure!(matches!(e.as_str(), "cbz" | "cbr" | "cb7" | "zip"), "this isn't a comic");
            if b.r.would("put in ComicInfo.xml".into()) {
                return next;
            }
            let (d, p) = pages(b.r).await?;
            if d.join("ComicInfo.xml").exists() {
                b.r.log.line("It has a ComicInfo.xml already.");
                return next;
            }
            let stem = b.r.orig.file_stem().unwrap_or_default().to_string_lossy().to_string();
            tokio::fs::write(d.join("ComicInfo.xml"), comic_info(&stem, p.len())).await?;
            // RAR can only be unpacked, so a CBR becomes a CBZ.
            let out = pack(b.r, &d, if e == "cb7" { "cb7" } else { "cbz" }).await?;
            let _ = tokio::fs::remove_dir_all(d).await;
            b.r.set_work(out).await;
        }
        "ebook_converter" => {
            let to = b.text("book_format");
            if ext_of(&work) == to {
                return Ok(Go::Out(1));
            }
            if b.r.would(format!("book {} → {}", ext_of(&work).to_uppercase(), to.to_uppercase())) {
                return next;
            }
            let out = b.r.fresh(&to).await?;
            script::tool("ebook-convert", &[work.display().to_string(), out.display().to_string()], 2 * 3600, b.r).await?;
            ensure!(out.exists(), "no book came out");
            b.r.set_work(out).await;
        }
        "pdf_contains_text" | "pdf_matches_text" | "pdf_to_text_file" => {
            let said = script::tool("pdftotext", &["-q".into(), "-enc".into(), "UTF-8".into(), work.display().to_string(), "-".into()], 1800, b.r).await?;
            // Lines are broken where the page ends, not where the words do.
            let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
            match kind.as_str() {
                "pdf_contains_text" => {
                    let want = flat(&b.text("text"));
                    return b.yn(!want.is_empty() && flat(&said).contains(&want));
                }
                "pdf_matches_text" => return b.yn(text::matches(&said, &b.text("pattern"))),
                _ => {}
            }
            let to = own_file(b, "output_file", "txt")?;
            if b.r.would(format!("write {}", name_of(&to))) {
                return next;
            }
            let half = b.r.fresh_named("text.txt").await?;
            tokio::fs::write(&half, said).await?;
            b.r.save_beside(&half, &to).await?;
            b.r.set_work(to).await;
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_comics_name() {
        let x = comic_info("Saga & Co 012 (2019) (Digital) - The End", 20);
        assert!(x.contains("<Series>Saga &amp; Co</Series>") && x.contains("<Number>12</Number>") && x.contains("<Year>2019</Year>") && x.contains("<Title>The End</Title>"), "{x}");
        assert!(comic_info("One Shot", 3).contains("<Series>One Shot</Series>"));
    }
}
