//! Smart Reorder, ported from MetroQueue's `SmartReorder.kt`: an order where each song mixes well
//! into the next, by tempo and key. Pure.

use innertube::SongItem;

use super::planner::MusicalKey;
use super::tempo_key::TempoKey;

/// About the widest gap smart mix still matches.
const TEMPO_STEP: f64 = 0.06;
/// Beyond this keys clash, however far apart.
const MAX_KEY_COST: f64 = 3.0;
/// Between a match and a clash.
const UNKNOWN_COST: f64 = 2.0;

/// The indices of `songs` in their new order. The first song stays first; after it always comes
/// the closest song left. Songs without a clear tempo or key keep their order, at the end.
pub fn order(songs: &[TempoKey]) -> Vec<usize> {
    let (mut left, unknown): (Vec<usize>, Vec<usize>) =
        (1..songs.len()).partition(|&i| songs[i].is_known());
    let mut order: Vec<usize> = (0..songs.len().min(1)).collect();
    while !left.is_empty() {
        let last = &songs[order[order.len() - 1]];
        // `min_by` takes the first of equals, so ties keep their order.
        let next = (0..left.len())
            .min_by(|&a, &b| cost(last, &songs[left[a]]).total_cmp(&cost(last, &songs[left[b]])))
            .unwrap_or(0);
        order.push(left.remove(next));
    }
    order.extend(unknown);
    order
}

/// [`order`] for a queue, as indices into `items`: only songs after `current` move. Songs added by
/// hand stay where they are, and autoplay's songs stay behind the playlist's.
pub fn queue_order(items: &[SongItem], current: usize, keys: &[TempoKey]) -> Vec<usize> {
    let group = |i: usize| (items[i].queued || items[i].queued_end, items[i].autoplay);
    let mut result: Vec<usize> = (0..items.len()).collect();
    let mut start = current + 1;
    while start < items.len() {
        let end = (start..items.len()).find(|&i| group(i) != group(start)).unwrap_or(items.len());
        if !group(start).0 {
            // Continues from the song before the group, wherever that one ended up.
            let mut run = vec![result[start - 1]];
            run.extend(start..end);
            let run_keys: Vec<TempoKey> = run.iter().map(|&i| keys[i]).collect();
            for (at, i) in order(&run_keys).into_iter().enumerate().skip(1) {
                result[start - 1 + at] = run[i];
            }
        }
        start = end;
    }
    result
}

fn cost(from: &TempoKey, to: &TempoKey) -> f64 {
    tempo_cost(from.tempo(), to.tempo()) + key_cost(from.clear_key(), to.clear_key())
}

/// 1 for each [`TEMPO_STEP`] of difference; half and double time count as the same tempo.
fn tempo_cost(from: Option<f64>, to: Option<f64>) -> f64 {
    let (Some(from), Some(to)) = (from, to) else { return UNKNOWN_COST };
    let octaves = (to / from).log2();
    ((octaves - octaves.round()).abs().exp2() - 1.0) / TEMPO_STEP
}

/// 0 for the same key, 1 for a neighbour on the Camelot wheel, up to [`MAX_KEY_COST`].
fn key_cost(from: Option<MusicalKey>, to: Option<MusicalKey>) -> f64 {
    let (Some(from), Some(to)) = (from, to) else { return UNKNOWN_COST };
    let d = (from.camelot_number() - to.camelot_number()).abs();
    let steps = d.min(12 - d) + i32::from(from.minor != to.minor);
    f64::from(steps).min(MAX_KEY_COST)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(bpm: f64, tonic: i32) -> TempoKey {
        TempoKey {
            bpm,
            bpm_confidence: 1.0,
            key: Some(MusicalKey { tonic, minor: false, confidence: 1.0 }),
        }
    }

    const UNKNOWN: TempoKey = TempoKey { bpm: 0.0, bpm_confidence: 0.0, key: None };

    #[test]
    fn close_songs_end_up_next_to_each_other() {
        // C, then its fifth G, then D; the tempo jump last.
        assert_eq!(
            order(&[song(120.0, 0), song(170.0, 6), song(122.0, 2), song(121.0, 7)]),
            [0, 3, 2, 1]
        );
    }

    #[test]
    fn half_time_counts_as_the_same_tempo() {
        assert_eq!(order(&[song(140.0, 0), song(110.0, 0), song(70.0, 0)]), [0, 2, 1]);
    }

    #[test]
    fn unknown_songs_go_last_in_their_order() {
        assert_eq!(
            order(&[UNKNOWN, UNKNOWN, song(120.0, 0), UNKNOWN, song(121.0, 0)]),
            [0, 2, 4, 1, 3]
        );
        // Found, but not clearly.
        let vague = TempoKey { bpm: 120.0, bpm_confidence: 0.2, key: None };
        assert_eq!(order(&[song(120.0, 0), vague, song(180.0, 6)]), [0, 2, 1]);
    }

    #[test]
    fn equal_songs_keep_their_order() {
        assert_eq!(order(&[song(120.0, 0); 4]), [0, 1, 2, 3]);
        assert_eq!(order(&[]), [0usize; 0]);
    }

    #[test]
    fn a_queue_keeps_what_played_and_what_was_added_by_hand_in_place() {
        let item = |queued, queued_end, autoplay| SongItem {
            queued,
            queued_end,
            autoplay,
            ..SongItem::default()
        };
        let playlist = || item(false, false, false);
        let items = [
            playlist(), // played
            playlist(), // playing
            item(true, false, false),
            playlist(),
            playlist(),
            item(false, true, false),
            item(false, false, true),
            item(false, false, true),
        ];
        let far = song(170.0, 6);
        let near = song(120.0, 0);
        let keys = [far, near, near, far, near, near, far, near];
        assert_eq!(queue_order(&items, 1, &keys), [0, 1, 2, 4, 3, 5, 7, 6]);
        assert_eq!(queue_order(&items, 7, &keys), [0, 1, 2, 3, 4, 5, 6, 7]);
    }
}
