//! Tempo and key of songs, for the BPM and key in song rows and for Smart Reorder. Read from the
//! analyses Smart mix makes; songs without one are analysed in the background on request.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use innertube::SongItem;
use serde::Serialize;
use tauri::Emitter;

use super::planner::{MixAnalysis, MusicalKey};
use super::{cached, ensure, reorder, ANALYSING, FAILED, HEAD, TAIL};
use crate::db::Db;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TempoKey {
    pub bpm: f64,
    pub bpm_confidence: f64,
    pub key: Option<MusicalKey>,
}

impl TempoKey {
    /// The clearer tempo and the clearer key of a song's analysed ends.
    fn of(ends: &[MixAnalysis]) -> Self {
        let tempo = ends.iter().max_by(|a, b| a.bpm_confidence.total_cmp(&b.bpm_confidence));
        TempoKey {
            bpm: tempo.map_or(0.0, |a| a.bpm),
            bpm_confidence: tempo.map_or(0.0, |a| a.bpm_confidence),
            key: ends
                .iter()
                .filter_map(|a| a.musical_key)
                .max_by(|a, b| a.confidence.total_cmp(&b.confidence)),
        }
    }

    pub fn tempo(&self) -> Option<f64> {
        (self.bpm > 0.0 && self.bpm_confidence >= super::planner::CONFIDENT_TEMPO)
            .then_some(self.bpm)
    }

    pub fn clear_key(&self) -> Option<MusicalKey> {
        self.key.filter(MusicalKey::is_confident)
    }

    pub fn is_known(&self) -> bool {
        self.tempo().is_some() || self.clear_key().is_some()
    }

    /// e.g. "124 · 8A", or only the part that is clear; empty when neither is.
    pub fn label(&self) -> String {
        let parts = [
            self.tempo().map(|bpm| format!("{bpm:.0}")),
            self.clear_key().map(|key| key.camelot_code()),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// `None` while the song hasn't been analysed.
pub fn known(db: &Db, video_id: &str) -> Option<TempoKey> {
    let ends: Vec<_> =
        [HEAD, TAIL].iter().filter_map(|&region| cached(db, video_id, region)).collect();
    (!ends.is_empty()).then(|| TempoKey::of(&ends))
}

/// What Smart Reorder did, or would do.
#[derive(Debug, Serialize)]
pub struct SmartOrder {
    /// Indices into the songs it was asked about.
    pub order: Vec<usize>,
    pub changed: bool,
    /// Songs that aren't analysed yet, so they are at the end. They are analysed now.
    pub missing: usize,
}

/// The order `songs` mix best in, starting with the first; for a queue (`current` set) only what
/// comes after the current song moves.
pub async fn smart_order(
    state: &Arc<AppState>,
    songs: Vec<SongItem>,
    current: Option<usize>,
) -> SmartOrder {
    let st = state.clone();
    let work = tauri::async_runtime::spawn_blocking(move || {
        let found: Vec<_> = songs.iter().map(|s| known(&st.db, &s.video_id)).collect();
        let keys: Vec<_> = found.iter().map(|k| k.unwrap_or_default()).collect();
        let order = match current {
            Some(current) => reorder::queue_order(&songs, current, &keys),
            None => reorder::order(&keys),
        };
        let upcoming = current.map_or(0, |c| c + 1);
        let mut seen = HashSet::new();
        let missing: Vec<SongItem> = songs
            .into_iter()
            .zip(&found)
            .skip(upcoming)
            .filter(|(s, k)| {
                k.is_none() && !has_failed(&s.video_id) && seen.insert(s.video_id.clone())
            })
            .map(|(s, _)| s)
            .collect();
        (order, missing)
    });
    let (order, missing) = work.await.unwrap_or_default();
    let result = SmartOrder {
        changed: order.iter().enumerate().any(|(at, &i)| at != i),
        order,
        missing: missing.len(),
    };
    request(state, missing);
    result
}

/// Before every song: YouTube blocks who asks for too many, and refuses playback too then. Also
/// before the first, which is often asked for just as playback starts.
const PAUSE: Duration = Duration::from_secs(2);
/// YouTube allows about 300 songs an hour without an account, and playback needs some of them.
const MAX_FAST_SONGS: u32 = 150;
const LONG_PAUSE: Duration = Duration::from_secs(15);
/// After a song was started, for it to load.
const PLAYBACK_PAUSE: Duration = Duration::from_secs(10);
/// After this many failures in a row YouTube is probably refusing, and more would prolong that.
const MAX_FAILURES: u32 = 3;
const BLOCKED_PAUSE: Duration = Duration::from_secs(30 * 60);

fn pause(failures_in_a_row: u32, fetched: u32) -> Duration {
    if failures_in_a_row >= MAX_FAILURES {
        BLOCKED_PAUSE
    } else if fetched >= MAX_FAST_SONGS {
        LONG_PAUSE
    } else {
        PAUSE
    }
}

/// `work`, dropped with `None` when `generation` moves meanwhile: a song was started, and resolving
/// it needs the same token and cipher locks.
async fn unless_playing<T>(
    generation: impl Fn() -> u64,
    work: impl Future<Output = T>,
) -> Option<T> {
    let before = generation();
    let started = async {
        while generation() == before {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::select! {
        done = work => Some(done),
        () = started => None,
    }
}

struct Fetch {
    pending: Vec<SongItem>,
    running: bool,
    failures_in_a_row: u32,
    fetched: u32,
}

static FETCH: Mutex<Fetch> =
    Mutex::new(Fetch { pending: Vec::new(), running: false, failures_in_a_row: 0, fetched: 0 });

/// Find the tempo and key of `songs`, one song at a time in the background. Each is announced with
/// a `tempo-key` event.
pub fn request(state: &Arc<AppState>, songs: Vec<SongItem>) {
    {
        let mut fetch = FETCH.lock().unwrap();
        for song in songs {
            if !fetch.pending.iter().any(|p| p.video_id == song.video_id) {
                fetch.pending.push(song);
            }
        }
        if fetch.running || fetch.pending.is_empty() {
            return;
        }
        fetch.running = true;
    }
    let state = state.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let song = {
                let mut fetch = FETCH.lock().unwrap();
                if fetch.pending.is_empty() {
                    fetch.running = false;
                    return;
                }
                fetch.pending.remove(0)
            };
            if known(&state.db, &song.video_id).is_none() && !has_failed(&song.video_id) {
                let (failures, fetched) = {
                    let fetch = FETCH.lock().unwrap();
                    (fetch.failures_in_a_row, fetch.fetched)
                };
                let sleep = |time| unless_playing(|| state.generation(), tokio::time::sleep(time));
                tokio::time::sleep(pause(failures, fetched) - PAUSE).await;
                if sleep(PAUSE).await.is_none() {
                    while sleep(PLAYBACK_PAUSE).await.is_none() {}
                }
                let url = unless_playing(|| state.generation(), state.analysis_url(&song)).await;
                let Some(url) = url else {
                    FETCH.lock().unwrap().pending.insert(0, song);
                    while sleep(PLAYBACK_PAUSE).await.is_none() {}
                    continue;
                };
                FETCH.lock().unwrap().fetched += 1;
                match url {
                    Ok(url) => {
                        let (st, id) = (state.clone(), song.video_id.clone());
                        let work = tauri::async_runtime::spawn_blocking(move || {
                            for region in [HEAD, TAIL] {
                                let _one = ANALYSING.lock().unwrap();
                                ensure(&st, &id, region, &url);
                            }
                            crate::audioproxy::unregister(&url);
                        });
                        let _ = work.await;
                        FETCH.lock().unwrap().failures_in_a_row =
                            if has_failed(&song.video_id) { failures + 1 } else { 0 };
                    }
                    // Offline or signed out: the others would fail too, so they wait for the next
                    // time they are asked for.
                    Err(e) if e.affects_every_track() => {
                        let mut fetch = FETCH.lock().unwrap();
                        fetch.pending.clear();
                        fetch.running = false;
                        return;
                    }
                    Err(_) => {
                        give_up(&song.video_id);
                        FETCH.lock().unwrap().failures_in_a_row = failures + 1;
                    }
                }
            }
            if let Some(found) = known(&state.db, &song.video_id) {
                let payload = serde_json::json!({ "id": song.video_id, "label": found.label() });
                let _ = state.app.emit("tempo-key", payload);
            }
        }
    });
}

fn has_failed(video_id: &str) -> bool {
    let failed = FAILED.lock().unwrap();
    let has = |region| failed.as_ref().is_some_and(|f| f.contains(&(video_id.to_owned(), region)));
    has(HEAD) && has(TAIL)
}

fn give_up(video_id: &str) {
    let mut failed = FAILED.lock().unwrap();
    failed.get_or_insert_with(HashSet::new).extend([HEAD, TAIL].map(|r| (video_id.to_owned(), r)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(bpm: f64, bpm_confidence: f64, key_confidence: f64) -> MixAnalysis {
        serde_json::from_value(serde_json::json!({
            "trackDurationMs": 0, "regionStartMs": 0, "regionEndMs": 0,
            "bpm": bpm, "bpmConfidence": bpm_confidence,
            "beatPhaseMs": 0, "firstBeatMs": 0, "audioStartMs": 0, "introEndMs": 0,
            "outroStartMs": 0, "endOfAudioMs": 0, "loudnessDb": 0.0, "bodyDb": 0.0, "peakDb": 0.0,
            "musicalKey": { "tonic": 9, "minor": true, "confidence": key_confidence }
        }))
        .unwrap()
    }

    #[test]
    fn labels_show_only_what_is_clear() {
        assert_eq!(TempoKey::of(&[end(123.6, 0.9, 0.9)]).label(), "124 · 8A");
        assert_eq!(TempoKey::of(&[end(123.6, 0.9, 0.1)]).label(), "124");
        assert_eq!(TempoKey::of(&[end(123.6, 0.1, 0.9)]).label(), "8A");
        assert_eq!(TempoKey::of(&[end(123.6, 0.1, 0.1)]).label(), "");
    }

    #[test]
    fn repeated_failures_pause_for_longer() {
        assert_eq!([0, 2, 3, 4].map(|n| pause(n, 9)), [PAUSE, PAUSE, BLOCKED_PAUSE, BLOCKED_PAUSE]);
        assert_eq!([149, 150].map(|n| pause(0, n)), [PAUSE, LONG_PAUSE]);
    }

    #[tokio::test]
    async fn starting_a_song_drops_the_work() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let generation = AtomicU64::new(1);
        let read = || generation.load(Ordering::SeqCst);
        assert_eq!(unless_playing(read, async { 5 }).await, Some(5));
        let play = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            generation.store(2, Ordering::SeqCst);
        };
        let (dropped, ()) = tokio::join!(unless_playing(read, std::future::pending::<()>()), play);
        assert_eq!(dropped, None);
    }

    #[test]
    fn the_clearer_end_of_a_song_counts() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(known(&db, "a"), None);
        for (region, a) in [(HEAD, end(90.0, 0.3, 0.9)), (TAIL, end(124.0, 0.8, 0.2))] {
            db.put_mix_analysis("a", region, &serde_json::to_string(&a).unwrap());
        }
        assert_eq!(known(&db, "a").unwrap().label(), "124 · 8A");
    }
}
