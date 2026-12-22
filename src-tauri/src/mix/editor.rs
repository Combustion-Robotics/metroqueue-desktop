//! The transition editor's commands: what a pair of songs plays now, the analyses its waveforms
//! come from, and saving, deleting and previewing the user's own transition for the pair.

use std::sync::Arc;

use innertube::SongItem;
use player::Style;
use serde::Serialize;
use tauri::State;

use super::planner::{self, MixAnalysis, SmartMixReason, TransitionPlan};
use super::{Mode, Settings, HEAD, TAIL};
use crate::mqsync::{self, Transition};
use crate::state::AppState;

type St<'a> = State<'a, Arc<AppState>>;

/// How long before the overlap a preview starts.
const PREVIEW_LEAD_MS: i64 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Source {
    Off,
    Custom,
    Gapless,
    Smart,
    Crossfade,
}

/// What plays between two songs, and why.
#[derive(Debug, Serialize)]
struct Planned {
    source: Source,
    plan: Option<TransitionPlan>,
    reason: Option<SmartMixReason>,
}

/// What a value the user left alone is.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Auto {
    /// `None` until the outgoing song is analysed.
    style: Option<Style>,
    duration_ms: i64,
    end_ms: i64,
    start_ms: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionInfo {
    saved: Option<Transition>,
    tail: Option<MixAnalysis>,
    head: Option<MixAnalysis>,
    /// The songs' lengths, 0 when unknown.
    from_ms: i64,
    to_ms: i64,
    auto: Auto,
    planned: Planned,
}

/// The transition from `from` into `to`: the saved one, what is left on automatic, and what plays,
/// with `draft` (unsaved edits) in place of the saved one when given.
#[tauri::command]
pub fn get_transition(
    state: St<'_>,
    from: SongItem,
    to: SongItem,
    draft: Option<Transition>,
) -> TransitionInfo {
    let s = super::settings(&state.db);
    let tail = super::cached(&state.db, &from.video_id, TAIL);
    let head = super::cached(&state.db, &to.video_id, HEAD);
    let from_ms = super::track_ms(&from, 0.0, tail.as_ref());
    let to_ms = super::track_ms(&to, 0.0, head.as_ref());
    let saved = super::custom_transition(&state, &from, &to);
    let custom = draft.as_ref().or(saved.as_ref());
    TransitionInfo {
        auto: auto(&s, from_ms, tail.as_ref(), head.as_ref()),
        planned: planned(
            &s,
            custom,
            super::same_album(&from, &to),
            from_ms,
            tail.as_ref(),
            head.as_ref(),
        ),
        saved,
        tail,
        head,
        from_ms,
        to_ms,
    }
}

fn auto(
    s: &Settings,
    from_ms: i64,
    tail: Option<&MixAnalysis>,
    head: Option<&MixAnalysis>,
) -> Auto {
    let smart = tail.and_then(|t| planner::smart_mix(t, head, from_ms, s.duration_ms, None, true));
    let duration_ms =
        smart.map(|(p, _)| p.duration_ms).filter(|ms| *ms > 0).unwrap_or(s.duration_ms);
    Auto {
        style: smart.map(|(p, _)| p.style),
        duration_ms: duration_ms.clamp(planner::CUSTOM_MIN_MS, planner::CUSTOM_MAX_MS),
        end_ms: tail.map_or(from_ms, |t| t.end_of_audio_ms.min(from_ms)),
        start_ms: head.map_or(0, planner::intro_skip_ms),
    }
}

/// The plan [`super::plan`] makes in time for the transition, at normal speed and pitch.
fn planned(
    s: &Settings,
    custom: Option<&Transition>,
    same_album: bool,
    from_ms: i64,
    tail: Option<&MixAnalysis>,
    head: Option<&MixAnalysis>,
) -> Planned {
    let of = |source, plan| Planned { source, plan, reason: None };
    if s.mode == Mode::Off {
        return of(Source::Off, None);
    }
    if let Some(c) = custom {
        return of(Source::Custom, planner::custom(c, from_ms, tail, head, true));
    }
    if s.gapless && same_album {
        return of(Source::Gapless, None);
    }
    if s.mode == Mode::Smart {
        if let Some((plan, reason)) =
            tail.and_then(|t| planner::smart_mix(t, head, from_ms, s.duration_ms, s.style, true))
        {
            return Planned { source: Source::Smart, plan: Some(plan), reason: Some(reason) };
        }
    }
    let style = s.style.unwrap_or_default();
    let duration_ms = if style == Style::Cut { 0 } else { s.duration_ms };
    let plan = (from_ms > s.duration_ms).then(|| TransitionPlan {
        start_position_ms: from_ms - duration_ms.max(planner::CUT_END_MARGIN_MS),
        duration_ms,
        incoming_start_ms: None,
        style,
        echo_delay_ms: None,
        incoming_speed: 1.0,
        curves: None,
    });
    of(if s.mode == Mode::Smart { Source::Smart } else { Source::Crossfade }, plan)
}

/// Analyses the end (`tail`) or the start of a song, unless that is stored with its waveform
/// already. False when it can't be; [`get_transition`] reads the result.
#[tauri::command]
pub async fn analyse_song_end(state: St<'_>, song: SongItem, tail: bool) -> Result<bool, String> {
    let region = if tail { TAIL } else { HEAD };
    let st = state.inner().clone();
    let done = move |st: &AppState, id: &str| {
        super::cached(&st.db, id, region).is_some_and(|a| a.waveform.is_some())
    };
    if done(&st, &song.video_id) {
        return Ok(true);
    }
    let Some(url) = st.stream_url(&song).await else { return Ok(false) };
    tauri::async_runtime::spawn_blocking(move || {
        let _one = super::ANALYSING.lock().unwrap();
        // The player may have analysed it while this waited.
        if !done(&st, &song.video_id) {
            super::analyse(&st, &song.video_id, region, &url);
        }
        done(&st, &song.video_id)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn save_transition(state: St<'_>, transition: Transition) -> Result<(), String> {
    let (from, to) = (transition.from_id.clone(), transition.to_id.clone());
    mqsync::save_transition(&state.app, transition);
    state.transition_changed(&from, &to).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_transition(
    state: St<'_>,
    from_id: String,
    to_id: String,
) -> Result<(), String> {
    mqsync::delete_transition(&state.app, &from_id, &to_id);
    state.transition_changed(&from_id, &to_id).await;
    Ok(())
}

/// Saves `transition` and plays it from a few seconds before it starts. False when it can't play:
/// Mix is off, or the songs aren't next to each other in the queue.
#[tauri::command]
pub async fn preview_transition(
    state: St<'_>,
    from: SongItem,
    to: SongItem,
    transition: Transition,
) -> Result<bool, String> {
    if !state.player.crossfades() {
        return Ok(false);
    }
    let info = get_transition(state.clone(), from.clone(), to.clone(), Some(transition.clone()));
    let Some(plan) = info.planned.plan else { return Ok(false) };
    mqsync::save_transition(&state.app, transition);
    // Resolved up front, or the next song may not be loaded by the time the overlap starts.
    state.stream_url(&to).await;
    let start_ms = (plan.start_position_ms - PREVIEW_LEAD_MS).max(0);
    Ok(state.play_pair(&from.video_id, &to.video_id, start_ms as f64 / 1000.0).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(mode: Mode) -> Settings {
        Settings { mode, style: None, duration_ms: 8_000, on_skip: true, gapless: true }
    }

    fn transition(style: &str) -> Transition {
        Transition {
            from_id: "a".into(),
            to_id: "b".into(),
            style: style.into(),
            duration_ms: 6_000,
            outgoing_end_ms: Some(180_000),
            incoming_start_ms: Some(4_000),
            tempo_match: true,
            updated_at: 0,
            curves: None,
        }
    }

    #[test]
    fn a_custom_transition_wins_over_everything_but_off() {
        let t = transition("ECHO");
        let p = planned(&settings(Mode::Crossfade), Some(&t), true, 200_000, None, None);
        assert_eq!(p.source, Source::Custom);
        let plan = p.plan.unwrap();
        assert_eq!((plan.start_position_ms, plan.duration_ms), (174_000, 6_000));
        assert_eq!(plan.incoming_start_ms, Some(4_000));
        let off = planned(&settings(Mode::Off), Some(&t), true, 200_000, None, None);
        assert_eq!((off.source, off.plan), (Source::Off, None));
    }

    #[test]
    fn without_one_albums_are_gapless_and_the_rest_crossfades() {
        let s = settings(Mode::Crossfade);
        assert_eq!(planned(&s, None, true, 200_000, None, None).source, Source::Gapless);
        let p = planned(&s, None, false, 200_000, None, None);
        assert_eq!(p.source, Source::Crossfade);
        assert_eq!(p.plan.unwrap().start_position_ms, 192_000);
        let cut = Settings { style: Some(Style::Cut), ..s };
        let plan = planned(&cut, None, false, 200_000, None, None).plan.unwrap();
        assert_eq!((plan.start_position_ms, plan.duration_ms), (199_850, 0));
    }

    #[test]
    fn automatic_values_follow_the_settings_until_the_songs_are_analysed() {
        assert_eq!(
            auto(&settings(Mode::Smart), 200_000, None, None),
            Auto { style: None, duration_ms: 8_000, end_ms: 200_000, start_ms: 0 }
        );
    }
}
