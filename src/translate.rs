//! Lyrics in the listener's language, and in Latin letters, for songs whose lyrics don't bring
//! them: Unison's translator first, then Google Translate for what's missing.
//!
//! Adapted from ytm-rs (`translate.rs`), GPL-3.0. Nothing is sent before it's switched on in
//! Settings.

use std::time::Duration;

use serde_json::Value;

const UNISON_TRANSLATE: &str = "https://unison.betterlyrics.org/translate";
/// Same API under two client IDs. Google sometimes answers the first with a 429
/// "automated queries" page for a while; the Chrome dictionary extension's client
/// keeps working when it does.
const ENDPOINTS: [(&str, &str); 2] = [
    ("https://translate.googleapis.com/translate_a/single", "gtx"),
    ("https://clients5.google.com/translate_a/single", "dict-chrome-ex"),
];
const BATCH_SEPARATOR: &str = "\n\n;\n\n";

/// What goes under each line, as many as there are lines.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub roman: Vec<Option<String>>,
    pub trans: Vec<Option<String>>,
}

/// `lines` in Latin letters with `roman`, and in the language `target` if there is one.
/// `lang` is the one the lyrics say they're in.
pub async fn extras(http: &reqwest::Client, lines: &[String], lang: Option<&str>, target: Option<&str>, romanize: bool) -> anyhow::Result<Extras> {
    // Choruses repeat: each line once.
    let mut uniq: Vec<&str> = Vec::new();
    for l in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        if !uniq.contains(&l) {
            uniq.push(l);
        }
    }
    let (mut roman, mut trans) = (vec![None; uniq.len()], vec![None; uniq.len()]);
    let new = |i: usize, t: String| Some(t).filter(|t| !t.eq_ignore_ascii_case(uniq[i]));
    // Without a translation, only the lines in other letters are asked for.
    let ask: Vec<usize> = (0..uniq.len()).filter(|&i| target.is_some() || non_latin(uniq[i])).collect();
    if ask.is_empty() {
        return Ok(Extras { roman: vec![None; lines.len()], trans: vec![None; lines.len()] });
    }
    match ask_unison(http, &ask.iter().map(|&i| uniq[i]).collect::<Vec<_>>(), lang, target.unwrap_or("en")).await {
        Ok(rows) => {
            for (&i, (t, r)) in ask.iter().zip(rows) {
                trans[i] = t.and_then(|t| new(i, t));
                roman[i] = r.filter(|_| non_latin(uniq[i])).and_then(|r| new(i, r));
            }
        }
        Err(e) => log::info!("unison translate: {e:#}"),
    }
    let need: Vec<usize> = (0..uniq.len()).filter(|&i| romanize && roman[i].is_none() && non_latin(uniq[i])).collect();
    if !need.is_empty() {
        let texts: Vec<&str> = need.iter().map(|&i| uniq[i]).collect();
        for (&i, r) in need.iter().zip(google_romanize(http, &texts, &romanization_language(lang, &texts)).await?) {
            roman[i] = r.and_then(|r| new(i, r));
        }
    }
    let mut need: Vec<usize> = (0..uniq.len()).filter(|&i| trans[i].is_none()).collect();
    if let Some(target) = target
        && !need.is_empty()
        && lang.is_none_or(|l| !same_lang(l, target) || need.iter().any(|&i| non_latin(uniq[i])))
    {
        // Lines in other letters first, so one language leads what Google takes it for.
        need.sort_by_key(|&i| !non_latin(uniq[i]));
        let texts: Vec<&str> = need.iter().map(|&i| uniq[i]).collect();
        for (&i, t) in need.iter().zip(google_translate(http, &texts, target).await?) {
            trans[i] = t.and_then(|t| new(i, t));
        }
    }
    let each = |table: &[Option<String>]| lines.iter().map(|l| table[uniq.iter().position(|u| *u == l.trim())?].clone()).collect();
    Ok(Extras { roman: each(&roman), trans: each(&trans) })
}

/// Unison answers translation and romanization for every line in one request.
async fn ask_unison(http: &reqwest::Client, lines: &[&str], lang: Option<&str>, target: &str) -> anyhow::Result<Vec<(Option<String>, Option<String>)>> {
    let mut body = serde_json::json!({ "lines": lines, "to": target });
    if let Some(l) = lang {
        body["from"] = l.into();
    }
    let v: Value = http.post(UNISON_TRANSLATE).json(&body).timeout(Duration::from_secs(15)).send().await?.error_for_status()?.json().await?;
    let rows = v["lines"].as_array().ok_or_else(|| anyhow::anyhow!("{}", v["error"].as_str().unwrap_or("no lines")))?;
    anyhow::ensure!(rows.len() == lines.len(), "unison answered {} lines for {}", rows.len(), lines.len());
    Ok(rows
        .iter()
        .map(|r| {
            let t = r["translation"].as_str().filter(|_| r["needsTranslation"].as_bool().unwrap_or(true)).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            let ro = r["romanization"].as_str().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            (t, ro)
        })
        .collect())
}

async fn google(http: &reqwest::Client, query: &[(&str, &str)], text: &str) -> anyhow::Result<Value> {
    let mut last = None;
    for (url, client) in ENDPOINTS {
        let mut q = vec![("client", client)];
        q.extend_from_slice(query);
        let resp = http.post(url).query(&q).form(&[("q", text)]).timeout(Duration::from_secs(15)).send().await?;
        match resp.error_for_status() {
            Ok(r) => return Ok(r.json().await?),
            Err(e) => last = Some(e),
        }
    }
    Err(last.expect("at least one endpoint").into())
}

/// Romanization comes back as one run-on string, so lines are joined with a numeric
/// separator that survives (`romanizeBatch`).
async fn google_romanize(http: &reqwest::Client, lines: &[&str], lang: &str) -> anyhow::Result<Vec<Option<String>>> {
    let mut sep = "0000".to_owned();
    while lines.iter().any(|l| l.contains(&sep)) {
        sep.push('0');
    }
    let latn = format!("{lang}-Latn");
    let v = google(http, &[("sl", lang), ("tl", &latn), ("dt", "t"), ("dt", "rm")], &lines.join(&format!(" {sep} "))).await?;
    let mut full = String::new();
    for part in v[0].as_array().into_iter().flatten() {
        if let Some(r) = part[3].as_str().or_else(|| part[2].as_str()) {
            full.push_str(r);
        }
    }
    let out: Vec<Option<String>> = full.split(sep.as_str()).map(|s| Some(s.trim().to_owned()).filter(|s| !s.is_empty())).collect();
    anyhow::ensure!(out.len() == lines.len(), "romanization split into {} parts, expected {}", out.len(), lines.len());
    Ok(out)
}

/// `translateBatch`'s Google pass: lines joined with a separator Google keeps.
async fn google_translate(http: &reqwest::Client, lines: &[&str], target: &str) -> anyhow::Result<Vec<Option<String>>> {
    let v = google(http, &[("sl", "auto"), ("tl", target), ("dt", "t")], &lines.join(BATCH_SEPARATOR)).await?;
    let text: String = v[0].as_array().into_iter().flatten().filter_map(|s| s[0].as_str()).collect();
    let mut out: Vec<String> = text.split(BATCH_SEPARATOR).map(str::to_owned).collect();
    if out.len() < lines.len() {
        let semi: Vec<String> = text.split(';').filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
        let nl: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect();
        if semi.len() == lines.len() {
            out = semi;
        } else if nl.len() == lines.len() {
            out = nl;
        } else if out.len() == 1 && lines.len() > 1 {
            anyhow::bail!("translation failed to split: expected {}, got 1", lines.len());
        }
    }
    Ok((0..lines.len()).map(|i| out.get(i).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())).collect())
}
fn same_lang(a: &str, b: &str) -> bool {
    let base = |s: &str| s.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    base(a) == base(b)
}

/// Languages Google romanizes (`ROMANIZATION_LANGUAGES`).
const ROMANIZATION_LANGUAGES: &[&str] = &["ja", "ko", "zh", "ru", "hi", "ar", "th", "el", "he", "bn", "ta", "te", "ml", "kn", "gu", "pa", "si", "my", "ka", "km", "lo", "uk", "bg", "sr", "fa", "ur"];

/// `resolveRomanizationLanguage`: the lyrics' language if Google romanizes it, else
/// the script most lines are written in.
fn romanization_language(lang: Option<&str>, lines: &[&str]) -> String {
    if let Some(l) = lang.filter(|l| ROMANIZATION_LANGUAGES.iter().any(|r| same_lang(l, r))) {
        return l.to_owned();
    }
    let mut tally: Vec<(&str, usize)> = Vec::new();
    for l in lines {
        if let Some(d) = script_language(l) {
            match tally.iter_mut().find(|(k, _)| *k == d) {
                Some((_, n)) => *n += 1,
                None => tally.push((d, 1)),
            }
        }
    }
    tally.into_iter().max_by_key(|(_, n)| *n).map_or("auto".to_owned(), |(k, _)| k.to_owned())
}

/// `detectNonLatinLanguage`: the language a script points to, in the same order.
#[allow(clippy::single_range_in_vec_init)]
fn script_language(s: &str) -> Option<&'static str> {
    let has = |r: &[std::ops::RangeInclusive<u32>]| s.chars().any(|c| r.iter().any(|r| r.contains(&(c as u32))));
    let table: &[(&[std::ops::RangeInclusive<u32>], &str)] = &[
        (&[0x3040..=0x309F, 0x30A0..=0x30FF, 0x31F0..=0x31FF, 0xFF66..=0xFF9F], "ja"),
        (&[0xAC00..=0xD7AF, 0x1100..=0x11FF, 0x3130..=0x318F], "ko"),
        (&[0x4E00..=0x9FFF, 0x3400..=0x4DBF, 0xF900..=0xFAFF, 0x20000..=0x2A6DF], "zh"),
        (&[0x0400..=0x04FF, 0x0500..=0x052F], "ru"),
        (&[0x0900..=0x097F], "hi"),
        (&[0x0600..=0x06FF, 0x0750..=0x077F], "ar"),
        (&[0x0E00..=0x0E7F], "th"),
        (&[0x0370..=0x03FF], "el"),
        (&[0x0590..=0x05FF], "he"),
        (&[0x0980..=0x09FF], "bn"),
        (&[0x0B80..=0x0BFF], "ta"),
        (&[0x0C00..=0x0C7F], "te"),
        (&[0x0D00..=0x0D7F], "ml"),
        (&[0x0C80..=0x0CFF], "kn"),
        (&[0x0A80..=0x0AFF], "gu"),
        (&[0x0A00..=0x0A7F], "pa"),
        (&[0x0D80..=0x0DFF], "si"),
        (&[0x1000..=0x109F], "my"),
        (&[0x10A0..=0x10FF], "ka"),
        (&[0x1780..=0x17FF], "km"),
        (&[0x0E80..=0x0EFF], "lo"),
    ];
    table.iter().find(|(r, _)| has(r)).map(|(_, l)| *l)
}

/// Whether a line has letters outside the Latin script (kana, hangul, Cyrillic, ...).
fn non_latin(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() && !matches!(c as u32, 0..=0x024F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xFF21..=0xFF5A))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_letters_apart() {
        assert_eq!(["さくら", "사랑", "愛", "любовь", "élan"].map(script_language), [Some("ja"), Some("ko"), Some("zh"), Some("ru"), None]);
        assert!(non_latin("愛 love") && !non_latin("élan ♪"));
        assert_eq!(romanization_language(None, &["桜", "さくら", "さくら"]), "ja");
        assert!(same_lang("zh-Hans", "zh"));
    }

    /// Asks the real services, a made-up line.
    #[tokio::test]
    #[ignore]
    async fn translates_a_line() {
        let lines = ["今日はとても良い天気です".to_owned(), String::new(), "la la".to_owned()];
        let e = extras(&reqwest::Client::new(), &lines, None, Some("en"), true).await.unwrap();
        assert!(e.trans[0].as_ref().is_some_and(|t| t.to_lowercase().contains("weather")), "{e:?}");
        assert!(e.roman[0].as_ref().is_some_and(|r| r.is_ascii() || r.contains('ō')) && e.trans[1].is_none(), "{e:?}");
    }
}
