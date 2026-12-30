//! The model on call: one OpenAI-compatible `chat/completions` endpoint, one request at a time (a small local server serves
//! one), a timeout, and a cooling-off that doubles after each failure. When the server is down the butler works without it.
use prompt::Diag;
use serde_json::json;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
};
use winrust_common::{config::ButlerConfig, http};

pub mod prompt;

const TIMEOUT_MS: u32 = 30_000;
/// Listing the models is a small call; it gets less time than a model that thinks before it answers.
const LIST_TIMEOUT_MS: u32 = 5_000;
/// A thinking model spends a few hundred tokens before the JSON: with 500 it was cut off inside the thinking (seen live).
const MAX_TOKENS: u16 = 1500;
const FIRST_PAUSE: u64 = 300;
const LONGEST_PAUSE: u64 = 6 * 3600;
/// A server that is not there at all (a model server is started and stopped by hand) is asked again this soon at
/// first: a refused connection costs nothing, and a pause of hours would keep the butler silent long after the server
/// came back. A pause that stayed there would fill the ledger with the same line all day while the server is off, so
/// from the third failure in a row it doubles like any other.
const RETRY_OFFLINE: u64 = 15 * 60;

pub struct Brain {
    cfg: ButlerConfig,
    inflight: AtomicBool,
    cooldown_until: AtomicU64,
    fails: AtomicU32,
    model: Mutex<Option<String>>,
    last_ok: AtomicU64,
    last_error: Mutex<String>,
}

/// One request at a time: the flag goes back whatever happens in between.
struct Busy<'a>(&'a AtomicBool);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

fn backoff(fails: u32) -> u64 {
    FIRST_PAUSE.saturating_mul(1u64 << fails.saturating_sub(1).min(10)).min(LONGEST_PAUSE)
}

/// The cooling-off after the `fails`-th failure in a row.
fn pause_after(fails: u32, offline: bool) -> u64 {
    let pause = backoff(fails);
    if offline { pause.max(RETRY_OFFLINE) } else { pause }
}

impl Brain {
    pub fn new(cfg: ButlerConfig) -> Self {
        Self { cfg, inflight: AtomicBool::new(false), cooldown_until: AtomicU64::new(0), fails: AtomicU32::new(0), model: Mutex::new(None), last_ok: AtomicU64::new(0), last_error: Mutex::new(String::new()) }
    }

    /// Whether a question may be asked now: nothing in flight, and the cooling-off over.
    pub fn ready(&self, now: u64) -> bool {
        !self.inflight.load(Relaxed) && now >= self.cooldown_until.load(Relaxed)
    }

    /// For the state file and `--doctor`.
    pub fn status(&self) -> serde_json::Value {
        json!({
            "endpoint": self.cfg.endpoint,
            "model": self.model.lock().map(|m| m.clone().unwrap_or_default()).unwrap_or_default(),
            "last_ok": self.last_ok.load(Relaxed),
            "cooldown_until": self.cooldown_until.load(Relaxed),
            "fails": self.fails.load(Relaxed),
            "last_error": self.last_error.lock().map(|e| e.clone()).unwrap_or_default(),
        })
    }

    /// The bearer token: the config's, or the first line of the key file (a llama-server started with `--api-key-file`).
    pub fn key(&self) -> String {
        if !self.cfg.api_key.trim().is_empty() {
            return self.cfg.api_key.trim().to_string();
        }
        let path = self.cfg.api_key_file.trim();
        if path.is_empty() {
            return String::new();
        }
        std::fs::read_to_string(path).ok().and_then(|t| t.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())).unwrap_or_default()
    }

    /// The model the config names, or the first one the server lists (read once).
    pub fn model(&self, now: u64) -> Result<String, String> {
        if !self.cfg.model.trim().is_empty() {
            return Ok(self.cfg.model.trim().to_string());
        }
        if let Some(m) = self.model.lock().ok().and_then(|m| m.clone()) {
            return Ok(m);
        }
        let url = winrust_common::http::parse_url(&self.cfg.endpoint).ok_or("the endpoint is not an http(s) URL")?;
        let r = self.pass(now, || http::get(&format!("{}/models", url.base()), &self.key(), LIST_TIMEOUT_MS))?;
        let m = prompt::first_model(&r.body).ok_or_else(|| format!("the server lists no model: {}", tail(&r.body)))?;
        if let Ok(mut slot) = self.model.lock() {
            *slot = Some(m.clone());
        }
        Ok(m)
    }

    /// One question; the answer as the model wrote it.
    pub fn chat(&self, now: u64, system: &str, user: &str) -> Result<String, String> {
        let model = self.model(now)?;
        let body = json!({"model": model, "stream": false, "temperature": 0.2, "max_tokens": MAX_TOKENS, "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}]});
        let r = self.pass(now, || http::post_json(&self.cfg.endpoint, &body.to_string(), &self.key(), TIMEOUT_MS))?;
        if !(200..300).contains(&r.status) {
            return Err(format!("HTTP {}: {}", r.status, tail(&r.body)));
        }
        prompt::content(&r.body).ok_or_else(|| format!("no answer in the response: {}", tail(&r.body)))
    }

    /// Asks and reads the answer; a failure is an Err the caller writes to the ledger.
    pub fn ask(&self, now: u64, system: &str, user: &str) -> Result<Diag, String> {
        let reply = prompt::parse(&self.chat(now, system, user)?);
        reply.diag.ok_or_else(|| format!("the answer was not the JSON asked for: {}", reply.raw))
    }

    /// One flight at a time; a failure starts a cooling-off that doubles, a success ends it.
    fn pass<T>(&self, now: u64, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.inflight.swap(true, Relaxed) {
            return Err("busy: another question is being asked".into());
        }
        let _busy = Busy(&self.inflight);
        let until = self.cooldown_until.load(Relaxed);
        if now < until {
            return Err(format!("cooling down until {until}"));
        }
        let r = f();
        match &r {
            Ok(_) => {
                self.fails.store(0, Relaxed);
                self.cooldown_until.store(0, Relaxed);
                self.last_ok.store(now, Relaxed);
                if let Ok(mut e) = self.last_error.lock() {
                    *e = String::new();
                }
            }
            Err(e) => {
                let fails = self.fails.fetch_add(1, Relaxed) + 1;
                let pause = pause_after(fails, e.contains("cannot connect"));
                self.cooldown_until.store(now.saturating_add(pause), Relaxed);
                if let Ok(mut last) = self.last_error.lock() {
                    *last = e.clone();
                }
            }
        }
        r
    }
}

fn tail(s: &str) -> String {
    s.trim().chars().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_doubles_and_stops_at_six_hours() {
        assert_eq!((backoff(0), backoff(1), backoff(2), backoff(3), backoff(8), backoff(40)), (300, 300, 600, 1200, 6 * 3600, 6 * 3600));
    }

    #[test]
    fn an_absent_server_is_asked_again_soon_at_first_then_less_and_less() {
        let offline = |fails| pause_after(fails, true);
        assert_eq!((offline(1), offline(2), offline(3), offline(4), offline(6), offline(8), offline(30)), (15 * 60, 15 * 60, 20 * 60, 40 * 60, 160 * 60, 6 * 3600, 6 * 3600));
        assert_eq!((pause_after(1, false), pause_after(3, false)), (300, 1200), "any other failure doubles from five minutes");
    }

    #[test]
    fn the_key_comes_from_the_config_or_the_file() {
        let mut cfg = ButlerConfig::default();
        assert_eq!(Brain::new(cfg.clone()).key(), "");
        cfg.api_key = " sk-1 ".into();
        assert_eq!(Brain::new(cfg.clone()).key(), "sk-1");
        cfg.api_key = String::new();
        cfg.api_key_file = r"C:\no\such\key\file".into();
        assert_eq!(Brain::new(cfg).key(), "");
    }

    #[test]
    fn a_missing_server_is_a_failure_and_starts_a_cooldown() {
        let mut cfg = ButlerConfig::default();
        cfg.endpoint = "http://127.0.0.1:9/v1/chat/completions".into();
        cfg.model = "m".into();
        let b = Brain::new(cfg);
        assert!(b.ready(1000));
        let e = b.chat(1000, "s", "u").unwrap_err();
        assert!(e.contains("cannot connect") || e.contains("WinHTTP"), "{e}");
        assert!(!b.ready(1001) && !b.ready(1000 + RETRY_OFFLINE - 1) && b.ready(1000 + RETRY_OFFLINE), "an absent server is asked again within a quarter of an hour");
        assert!(b.chat(1010, "s", "u").unwrap_err().contains("cooling down"));
        // an hour apart, each failure is past the pause before it: 15, 15, 20, 40 minutes, then doubling
        let mut t = 1000 + RETRY_OFFLINE;
        for pause in [15 * 60, 20 * 60, 40 * 60] {
            let e = b.chat(t, "s", "u").unwrap_err();
            assert!(e.contains("cannot connect") || e.contains("WinHTTP"), "{e}");
            assert!(!b.ready(t + pause - 1) && b.ready(t + pause), "the pause after this failure is {pause} seconds");
            t += 3600;
        }
    }
}
