//! The shapes a user draws for a transition, as MetroQueue's `TransitionCurves.kt` has them (and as
//! they sync). Values are 0..1, and 1 is always untouched: full volume, flat EQ, open filter.

use serde::{Deserialize, Serialize};

/// A value `v` at `t` (0..1 across the overlap).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub t: f64,
    pub v: f64,
}

/// Three points in order of time.
pub type Curve = [CurvePoint; 3];

pub const FLAT: Curve =
    [CurvePoint { t: 0.0, v: 1.0 }, CurvePoint { t: 0.5, v: 1.0 }, CurvePoint { t: 1.0, v: 1.0 }];

/// One song's side of a transition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SongCurves {
    pub volume: Curve,
    pub low: Curve,
    pub mid: Curve,
    pub high: Curve,
    /// High-pass on the outgoing song, low-pass on the incoming one.
    pub filter: Curve,
}

impl Default for SongCurves {
    fn default() -> Self {
        Self { volume: FLAT, low: FLAT, mid: FLAT, high: FLAT, filter: FLAT }
    }
}

/// Played instead of the style's own shapes; the style only still decides whether there is an echo.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransitionCurves {
    pub outgoing: SongCurves,
    pub incoming: SongCurves,
}

/// A curve's value at `progress`: linear between its points, holding the first and last outside.
pub fn at(curve: &Curve, progress: f64) -> f64 {
    let [first, .., last] = curve;
    let value = if progress <= first.t {
        first.v
    } else {
        curve.windows(2).find(|w| progress <= w[1].t).map_or(last.v, |w| {
            w[0].v + (w[1].v - w[0].v) * (progress - w[0].t) / (w[1].t - w[0].t)
        })
    };
    value.clamp(0.0, 1.0)
}

fn is_flat(curve: &Curve) -> bool {
    curve.iter().all(|p| p.v == 1.0)
}

/// The EQ and filter curves at `progress`, as `af-command`s (target filter, command, value).
/// Flat curves have no filter at all.
pub fn commands(
    song: &SongCurves,
    outgoing: bool,
    progress: f64,
) -> Vec<(&'static str, &'static str, f64)> {
    let sweep = |from: f64, to: f64, at: f64| from * (to / from).powf(at);
    let mut commands = Vec::new();
    for (target, curve) in
        [("bass@low", &song.low), ("equalizer@mid", &song.mid), ("treble@high", &song.high)]
    {
        if !is_flat(curve) {
            commands.push((target, "g", -26.0 * (1.0 - at(curve, progress))));
        }
    }
    if !is_flat(&song.filter) {
        let open = at(&song.filter, progress);
        commands.push(if outgoing {
            ("highpass@sweep", "f", sweep(1_500.0, 20.0, open))
        } else {
            ("lowpass@sweep", "f", sweep(400.0, 20_000.0, open))
        });
    }
    commands
}

/// The lavfi filters [`commands`] steers, in their starting state; `None` when all are flat.
pub fn graph(song: &SongCurves, outgoing: bool) -> Option<String> {
    let filters: Vec<String> = commands(song, outgoing, 0.0)
        .into_iter()
        .map(|(target, command, value)| {
            let fixed = match target {
                "bass@low" => "f=200:width_type=q:width=0.7071",
                "equalizer@mid" => "f=1000:width_type=q:width=0.5",
                "treble@high" => "f=4000:width_type=q:width=0.7071",
                "highpass@sweep" => "width_type=q:width=0.9",
                _ => "width_type=q:width=0.7071",
            };
            format!("{target}={command}={value}:{fixed}")
        })
        .collect();
    (!filters.is_empty()).then(|| filters.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_is_linear_between_its_points_and_holds_outside_them() {
        let curve = [(0.2, 1.0), (0.4, 0.5), (0.8, 0.0)].map(|(t, v)| CurvePoint { t, v });
        for (progress, value) in [(0.0, 1.0), (0.2, 1.0), (0.3, 0.75), (0.6, 0.25), (1.0, 0.0)] {
            assert!((at(&curve, progress) - value).abs() < 1e-9, "at {progress}");
        }
        // Two points at the same time are a step, and values from elsewhere stay in range.
        let step = [(0.0, 7.0), (0.5, 1.0), (0.5, 0.0)].map(|(t, v)| CurvePoint { t, v });
        assert_eq!([0.0, 0.5, 0.51].map(|p| at(&step, p)), [1.0, 1.0, 0.0]);
    }
}
