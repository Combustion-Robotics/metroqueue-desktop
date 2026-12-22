// The transition editor's timeline as plain numbers: two songs on one time axis, what a drag does to
// them, and the part of the axis on screen. A port of MetroQueue's TransitionTimeline.kt. All times
// are ms; the outgoing song's positions are the axis. Checked by `timeline.check.ts`.
import type { MixAnalysis, MusicalKey } from './api';

export interface Timeline {
	fromMs: number;
	/** 0 when unknown. */
	toMs: number;
	/** Where the outgoing song has faded out. */
	endMs: number;
	/** The overlap, 0 for a cut. */
	durationMs: number;
	/** Where the incoming song starts, in its own time. */
	startMs: number;
	cut: boolean;
	tail: MixAnalysis | null;
	head: MixAnalysis | null;
	autoEndMs: number;
	autoStartMs: number;
}

export const MIN_DURATION_MS = 1_000;
export const MAX_DURATION_MS = 16_000;
/** Kept of the incoming song, however late it starts. */
const MIN_INCOMING_LEFT_MS = 1_000;
const STEP_MS = 10;
const FIT_MARGIN_MS = 8_000;
const EDGE_MS = 5_000;
const MIN_VISIBLE_MS = 2_000;
const WAVEFORM_SPAN_MS = 45_000;

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);

export const transitionStart = (m: Timeline) => m.endMs - m.durationMs;
/** A position in the incoming song, on the time axis. */
export const incomingToAxis = (m: Timeline, ms: number) => transitionStart(m) + ms - m.startMs;

export const confidentTempo = (a: MixAnalysis | null): a is MixAnalysis =>
	!!a && a.bpm > 0 && a.bpmConfidence >= 0.5;

export function nearestBeat(a: MixAnalysis | null, ms: number): number | null {
	if (!confidentTempo(a)) return null;
	const beat = 60_000 / a.bpm;
	return a.beatPhaseMs + Math.round((ms - a.beatPhaseMs) / beat) * beat;
}

/** The incoming start near `startMs` that puts a beat of the incoming song onto one of the outgoing. */
function beatAlignedStart(m: Timeline, startMs: number): number | null {
	const incoming = nearestBeat(m.head, startMs);
	if (incoming === null) return null;
	const at = transitionStart(m) + incoming - startMs;
	const outgoing = nearestBeat(m.tail, at);
	return outgoing === null ? null : Math.max(0, startMs - (outgoing - at));
}

// --- values within what can be played -----------------------------------------------------------------
const step = (ms: number) => Math.round(ms / STEP_MS) * STEP_MS;
export const clampEnd = (m: Timeline, ms: number) =>
	step(clamp(ms, Math.min(m.durationMs, m.fromMs), m.fromMs));
export const clampDuration = (m: Timeline, ms: number) =>
	step(clamp(ms, MIN_DURATION_MS, clamp(m.endMs, MIN_DURATION_MS, MAX_DURATION_MS)));
export const clampStart = (m: Timeline, ms: number) =>
	step(clamp(ms, 0, m.toMs ? Math.max(0, m.toMs - MIN_INCOMING_LEFT_MS) : Infinity));

// --- dragging -----------------------------------------------------------------------------------------
export type Target = 'pan' | 'end' | 'start' | 'incoming';
export type Edit = { endMs?: number; durationMs?: number; startMs?: number };

/** What the pointer takes hold of: the lower lane is the incoming song, the upper one has handles. */
export function hitTest(m: Timeline, v: View, x: number, inLowerLane: boolean, radius: number): Target {
	if (inLowerLane) return 'incoming';
	const toEnd = Math.abs(x - axisToX(v, m.endMs));
	const toStart = m.cut ? Infinity : Math.abs(x - axisToX(v, transitionStart(m)));
	if (Math.min(toEnd, toStart) > radius) return 'pan';
	return toStart < toEnd ? 'start' : 'end';
}

/** The edit that dragging `target` by `deltaMs` makes to `m` (as it was when the drag began).
 *  Values snap to a beat or their automatic position within `snapMs`; 0 doesn't snap. */
export function drag(m: Timeline, target: Target, deltaMs: number, snapMs: number): Edit {
	const snap = (ms: number, points: (number | null)[]) => {
		let best = ms;
		let distance = snapMs;
		for (const p of points) {
			if (p !== null && Math.abs(p - ms) < distance) {
				best = p;
				distance = Math.abs(p - ms);
			}
		}
		return best;
	};
	if (target === 'end') {
		const raw = m.endMs + deltaMs;
		return { endMs: clampEnd(m, snap(raw, [nearestBeat(m.tail, raw), m.autoEndMs])) };
	}
	if (target === 'start') {
		const raw = transitionStart(m) + deltaMs;
		return { durationMs: clampDuration(m, m.endMs - snap(raw, [nearestBeat(m.tail, raw)])) };
	}
	if (target === 'incoming') {
		// The song moves with the pointer, so its start point moves the other way.
		const raw = m.startMs - deltaMs;
		return { startMs: clampStart(m, snap(raw, [beatAlignedStart(m, raw), m.autoStartMs])) };
	}
	return {};
}

// --- the visible part of the axis ---------------------------------------------------------------------
export interface View {
	startMs: number;
	pxPerMs: number;
}

export const axisToX = (v: View, ms: number) => (ms - v.startMs) * v.pxPerMs;

/** The waveforms plus a margin, and always the whole transition. */
function bounds(m: Timeline): [number, number] {
	const from = Math.min(transitionStart(m), m.fromMs - WAVEFORM_SPAN_MS) - EDGE_MS;
	const to = Math.max(m.fromMs, incomingToAxis(m, WAVEFORM_SPAN_MS), m.endMs) + EDGE_MS;
	return [Math.max(from, -EDGE_MS), to];
}

export function clampView(v: View, m: Timeline, width: number): View {
	const [from, to] = bounds(m);
	const maxPx = width / MIN_VISIBLE_MS;
	const pxPerMs = clamp(v.pxPerMs, Math.min(width / (to - from), maxPx), maxPx);
	const span = width / pxPerMs;
	return { pxPerMs, startMs: clamp(v.startMs, from, Math.max(from, to - span)) };
}

/** The transition with some room around it. */
export function fit(m: Timeline, width: number): View {
	const startMs = transitionStart(m) - FIT_MARGIN_MS;
	return clampView({ startMs, pxPerMs: width / (m.durationMs + 2 * FIT_MARGIN_MS) }, m, width);
}

/** Zooms by `factor`, keeping what is under `x` in place. */
export function zoom(v: View, m: Timeline, width: number, factor: number, x: number): View {
	const at = v.startMs + x / v.pxPerMs;
	const { pxPerMs } = clampView({ ...v, pxPerMs: v.pxPerMs * factor }, m, width);
	return clampView({ pxPerMs, startMs: at - x / pxPerMs }, m, width);
}

export const pan = (v: View, m: Timeline, width: number, px: number): View =>
	clampView({ ...v, startMs: v.startMs + px / v.pxPerMs }, m, width);

// --- labels -------------------------------------------------------------------------------------------
/** `3:05.4` */
export function formatPosition(ms: number): string {
	const tenths = Math.round(Math.max(0, ms) / 100);
	const seconds = String(Math.floor(tenths / 10) % 60).padStart(2, '0');
	return `${Math.floor(tenths / 600)}:${seconds}.${tenths % 10}`;
}

const MAJOR = ['C', 'D♭', 'D', 'E♭', 'E', 'F', 'F♯', 'G', 'A♭', 'A', 'B♭', 'B'];
const MINOR = ['C', 'C♯', 'D', 'E♭', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'B♭', 'B'];

/** Its name and place on the Camelot wheel (A minor is `Am`, `8A`); null when it isn't clear. */
export function keyLabel(key: MusicalKey | null | undefined): { name: string; code: string } | null {
	if (!key || key.confidence < 0.5) return null;
	const relativeMajor = key.minor ? (key.tonic + 3) % 12 : key.tonic;
	return {
		name: key.minor ? `${MINOR[key.tonic]}m` : MAJOR[key.tonic],
		code: `${((relativeMajor * 7 + 7) % 12) + 1}${key.minor ? 'A' : 'B'}`
	};
}
