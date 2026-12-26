//! Solves the challenges on signed-in stream addresses (`sig` and `n`) with yt-dlp's EJS
//! solver, run by the iPhone's own JavaScriptCore.
//!
//! Adapted from ytm-rs (`jsc.rs`), GPL-3.0. YouTube's player script is prepared once per
//! version, which takes seconds, and kept on disk.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;

/// yt-dlp/ejs 0.9.0 (Unlicense; the lib bundles meriyah 7.4.2, ISC, and astring 1.9.0, MIT).
const LIB: &str = include_str!("../assets/ejs/yt.solver.lib.min.js");
const CORE: &str = include_str!("../assets/ejs/yt.solver.core.js");
/// JavaScriptCore alone lacks it: the lib copies syntax tree nodes, plain data.
const SHIM: &str = "globalThis.structuredClone ??= (x) => JSON.parse(JSON.stringify(x));";
/// YouTube rolls out new player versions every few days.
const FRESH: Duration = Duration::from_secs(3600);

#[derive(Clone)]
pub struct Player {
    /// The script's signature timestamp, which goes with each request.
    pub sts: u32,
    file: PathBuf,
}

#[derive(Default)]
pub struct Solver {
    current: tokio::sync::Mutex<Option<(Player, Instant)>>,
}

impl Solver {
    /// YouTube's current player for TVs, ready to solve with.
    pub async fn player(&self, http: &reqwest::Client) -> anyhow::Result<Player> {
        let mut current = self.current.lock().await;
        if let Some((player, _)) = current.as_ref().filter(|(_, at)| at.elapsed() < FRESH) {
            return Ok(player.clone());
        }
        let player = match (prepare(http).await, current.as_ref()) {
            (Ok(new), _) => new,
            // One a little old still solves.
            (Err(e), Some((old, _))) => {
                log::warn!("checking the player's version: {e:#}");
                old.clone()
            }
            (Err(e), None) => return Err(e),
        };
        *current = Some((player.clone(), Instant::now()));
        Ok(player)
    }
}

async fn prepare(http: &reqwest::Client) -> anyhow::Result<Player> {
    let iframe = http.get("https://www.youtube.com/iframe_api").send().await?.error_for_status()?.text().await?;
    let id = player_id(&iframe).context("YouTube's player has no version")?;
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    // The timestamp is in the name, so a file that's there says it all.
    let kept = std::fs::read_dir(&dir)?.flatten().find_map(|f| {
        let sts = f.file_name().to_str()?.strip_prefix(&format!("{id}-"))?.strip_suffix(".js")?.parse().ok()?;
        Some(Player { sts, file: f.path() })
    });
    if let Some(player) = kept {
        return Ok(player);
    }
    let started = Instant::now();
    let base = http.get(format!("https://www.youtube.com/s/player/{id}/player_ias_tcl.vflset/en_US/base.js")).send().await?.error_for_status()?.text().await?;
    let sts = signature_timestamp(&base).context("YouTube's player has no timestamp")?;
    let input = serde_json::json!({"type": "player", "player": base, "output_preprocessed": true, "requests": []});
    let out = eval(format!("{SHIM}\n{LIB}\nfunction require(name) {{ return lib.lib[name]; }}\n{CORE}\njsc.default({input}).preprocessed_player")).await.context("preparing YouTube's player")?;
    for old in std::fs::read_dir(&dir)?.flatten() {
        let _ = std::fs::remove_file(old.path());
    }
    let file = dir.join(format!("{id}-{sts}.js"));
    let part = dir.join("part");
    std::fs::write(&part, out)?;
    std::fs::rename(&part, &file)?;
    log::info!("player {id} prepared in {:.1} s", started.elapsed().as_secs_f32());
    Ok(Player { sts, file })
}

impl Player {
    /// The answers to a stream address's `n` and signature challenges.
    pub async fn solve(&self, n: Option<&str>, sig: Option<&str>) -> anyhow::Result<(Option<String>, Option<String>)> {
        let player = std::fs::read_to_string(&self.file)?;
        let input = serde_json::json!([n, sig]);
        let out = eval(format!("var _r = {{n: null, sig: null}};\n(function (_result) {{\n{player}\n}})(_r);\n(([n, sig]) => JSON.stringify([n && _r.n(n), sig && _r.sig(sig)]))({input})")).await.context("solving YouTube's address")?;
        Ok(serde_json::from_str(&out)?)
    }
}

/// Run `script`, off the async threads: it's slow, and deep in its own calls.
async fn eval(script: String) -> anyhow::Result<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new().name("js".into()).stack_size(16 << 20).spawn(move || tx.send(run(&script)))?;
    rx.await?
}

#[cfg(target_os = "ios")]
fn run(script: &str) -> anyhow::Result<String> {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    #[link(name = "JavaScriptCore", kind = "framework")]
    unsafe extern "C" {}

    autoreleasepool(|_| {
        // SAFETY: JSContext and JSValue as Apple documents them, on this thread alone.
        unsafe {
            let context: Retained<AnyObject> = msg_send![class!(JSContext), new];
            let value: Option<Retained<AnyObject>> = msg_send![&context, evaluateScript: &*NSString::from_str(script)];
            let thrown: Option<Retained<AnyObject>> = msg_send![&context, exception];
            let text = |v: &AnyObject| -> String {
                let s: Option<Retained<NSString>> = msg_send![v, toString];
                s.map(|s| s.to_string()).unwrap_or_default()
            };
            if let Some(e) = thrown {
                anyhow::bail!("js: {:.200}", text(&e));
            }
            Ok(text(&*value.context("js: no answer")?))
        }
    })
}

#[cfg(not(target_os = "ios"))]
fn run(_: &str) -> anyhow::Result<String> {
    anyhow::bail!("signed-in songs play on the iPhone only")
}

fn folder() -> PathBuf {
    let caches = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches")).filter(|d| cfg!(target_os = "ios") && d.is_dir());
    caches.unwrap_or_else(std::env::temp_dir).join("ytm-player")
}

/// `player\/5203c085\/` in iframe_api's script.
fn player_id(iframe: &str) -> Option<String> {
    iframe.match_indices("player").find_map(|(i, _)| {
        let rest = iframe[i + 6..].trim_start_matches(['\\', '/']);
        let id = rest.get(..8)?;
        (id.bytes().all(|b| b.is_ascii_hexdigit()) && rest[8..].starts_with(['\\', '/'])).then(|| id.to_owned())
    })
}

/// `signatureTimestamp:20802001` in the player script.
fn signature_timestamp(base: &str) -> Option<u32> {
    base.match_indices("signatureTimestamp").find_map(|(i, key)| {
        let rest = base[i + key.len()..].trim_start().strip_prefix(':')?.trim_start();
        let digits = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
        (5..=8).contains(&digits.len()).then(|| digits.parse().ok()).flatten()
    })
}

/// For `ios/try.sh`: whether the iPhone's JavaScript can do it all.
#[cfg(target_os = "ios")]
pub async fn try_out(http: &reqwest::Client) {
    let started = Instant::now();
    let solved = async { Solver::default().player(http).await?.solve(Some("ZdZIqFPQK-Ty8wId"), Some(&"AOq0QJ8wRgIhAL9vK3xT5mNpQrStUvWxYz".repeat(3))).await };
    match solved.await {
        Ok((Some(n), Some(sig))) if n != "ZdZIqFPQK-Ty8wId" && sig.len() > 80 => log::info!("player solves, all in {:.1} s", started.elapsed().as_secs_f32()),
        other => log::error!("player doesn't solve: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_players_version_and_timestamp() {
        assert_eq!(player_id(r"var a='https:\/\/www.youtube.com\/s\/player\/5203c085\/www-widgetapi.vflset'").as_deref(), Some("5203c085"));
        assert_eq!(signature_timestamp("x={signatureTimestamp:20802001,b:2}"), Some(20802001));
        assert_eq!(signature_timestamp("signatureTimestamp:208020011"), None);
    }
}
