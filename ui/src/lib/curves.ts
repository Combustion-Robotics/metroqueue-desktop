// The curves of a transition: per song its volume, three EQ bands and a filter, three points each.
// A port of MetroQueue's TransitionCurves.kt; the presets are the same. 1 is always untouched: full
// volume, flat EQ, open filter. Checked by `curves.check.ts`.
import type { TransitionStyle } from './api';
import { axisToX, nearestBeat, incomingToAxis, transitionStart, type Timeline, type View } from './timeline.ts';

/** `v` (0..1) at `t` (0..1 across the overlap). */
export interface CurvePoint {
	t: number;
	v: number;
}
/** In order of time; linear in between, and holding the first and last value outside. */
export type Curve = [CurvePoint, CurvePoint, CurvePoint];
export type CurveKind = 'volume' | 'low' | 'mid' | 'high' | 'filter';
export type SongCurves = Record<CurveKind, Curve>;
export interface TransitionCurves {
	outgoing: SongCurves;
	incoming: SongCurves;
}

export type CurveTab = 'volume' | 'eq' | 'filter';
export const TABS: CurveTab[] = ['volume', 'eq', 'filter'];
export const KINDS: Record<CurveTab, CurveKind[]> = {
	volume: ['volume'],
	eq: ['low', 'mid', 'high'],
	filter: ['filter']
};

const curve = (t0: number, v0: number, t1: number, v1: number, t2: number, v2: number): Curve => [
	{ t: t0, v: v0 },
	{ t: t1, v: v1 },
	{ t: t2, v: v2 }
];
const FLAT = curve(0, 1, 0.5, 1, 1, 1);
const OUT_AT_HALF = curve(0.45, 1, 0.5, 0.5, 0.55, 0);
const IN_AT_HALF = curve(0.45, 0, 0.5, 0.5, 0.55, 1);
const SWEEP_CLOSE = curve(0, 1, 0.3, 0.43, 1, 0);
const SWEEP_OPEN = curve(0, 0, 0.5, 0.41, 0.9, 1);

/** What a preset sets on each song; the rest of its tab is flat. */
interface Preset {
	id: string;
	out: Partial<SongCurves>;
	in: Partial<SongCurves>;
}
export const PRESETS: Record<CurveTab, Preset[]> = {
	volume: [
		{ id: 'smooth', out: { volume: curve(0, 1, 0.5, 0.25, 1, 0) }, in: { volume: curve(0, 0, 0.5, 0.75, 1, 1) } },
		{ id: 'even', out: { volume: curve(0, 1, 0.5, 0.71, 1, 0) }, in: { volume: curve(0, 0, 0.5, 0.71, 1, 1) } },
		{ id: 'quick_swap', out: { volume: OUT_AT_HALF }, in: { volume: IN_AT_HALF } },
		{ id: 'hold_then_drop', out: { volume: curve(0, 1, 0.75, 1, 1, 0) }, in: { volume: curve(0, 0, 0.25, 1, 1, 1) } },
		{ id: 'slow_build', out: { volume: curve(0, 1, 0.6, 0.8, 1, 0) }, in: { volume: curve(0, 0, 0.7, 0.3, 1, 1) } },
		{ id: 'both_full', out: {}, in: {} }
	],
	eq: [
		{ id: 'off', out: {}, in: {} },
		{ id: 'bass_swap', out: { low: OUT_AT_HALF }, in: { low: IN_AT_HALF } },
		{ id: 'bass_blend', out: { low: curve(0, 1, 0.5, 0.5, 1, 0) }, in: { low: curve(0, 0, 0.5, 0.5, 1, 1) } },
		{ id: 'bass_drop', out: { low: OUT_AT_HALF }, in: { low: curve(0, 0, 0.7, 0, 0.85, 1) } },
		{ id: 'vocal_swap', out: { mid: OUT_AT_HALF }, in: { mid: IN_AT_HALF } },
		{
			id: 'band_by_band',
			out: { low: curve(0.7, 1, 0.75, 0.5, 0.8, 0), mid: OUT_AT_HALF, high: curve(0.2, 1, 0.25, 0.5, 0.3, 0) },
			in: { low: curve(0.7, 0, 0.75, 0.5, 0.8, 1), mid: IN_AT_HALF, high: curve(0.2, 0, 0.25, 0.5, 0.3, 1) }
		}
	],
	filter: [
		{ id: 'off', out: {}, in: {} },
		{ id: 'sweep', out: { filter: SWEEP_CLOSE }, in: { filter: SWEEP_OPEN } },
		{ id: 'sweep_out', out: { filter: SWEEP_CLOSE }, in: {} },
		{ id: 'open_up', out: {}, in: { filter: SWEEP_OPEN } },
		{ id: 'late_sweep', out: { filter: curve(0, 1, 0.6, 1, 1, 0) }, in: { filter: curve(0, 0, 0.6, 0, 1, 1) } },
		{ id: 'quick_sweep', out: { filter: OUT_AT_HALF }, in: { filter: IN_AT_HALF } }
	]
};

const flat = (): SongCurves => ({ volume: FLAT, low: FLAT, mid: FLAT, high: FLAT, filter: FLAT });

export function applyPreset(tab: CurveTab, id: string, curves: TransitionCurves): TransitionCurves {
	const preset = PRESETS[tab].find((p) => p.id === id)!;
	const rest = Object.fromEntries(KINDS[tab].map((k) => [k, FLAT]));
	return {
		outgoing: { ...curves.outgoing, ...rest, ...preset.out },
		incoming: { ...curves.incoming, ...rest, ...preset.in }
	};
}

/** The preset a tab is on, or null once its points were moved. */
export function presetOf(tab: CurveTab, curves: TransitionCurves): string | null {
	const now = JSON.stringify(curves);
	return PRESETS[tab].find((p) => JSON.stringify(applyPreset(tab, p.id, curves)) === now)?.id ?? null;
}

/** The presets closest to what a style plays without curves; the fade is equal power here, unlike the
 *  phone's. */
export function curvesOf(style: TransitionStyle): TransitionCurves {
	const fade = applyPreset('volume', 'even', { outgoing: flat(), incoming: flat() });
	if (style === 'FILTER') return applyPreset('filter', 'sweep', applyPreset('eq', 'bass_swap', fade));
	if (style === 'RISE') return applyPreset('filter', 'sweep_out', applyPreset('eq', 'bass_drop', fade));
	return fade;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);

/** The curve (as it was when the drag began) with a point dragged by `deltaMs` and `deltaV`, kept
 *  between its neighbours and snapping to beats within `snapMs`. Where a song goes over into playing
 *  on its own (the outgoing one's first point, the incoming one's last) it is untouched, so there is
 *  no jump: that point only moves in time. */
export function dragPoint(
	m: Timeline,
	curve: Curve,
	index: number,
	deltaMs: number,
	deltaV: number,
	outgoing: boolean,
	snapMs: number
): Curve {
	const start = transitionStart(m);
	let ms = start + curve[index].t * m.durationMs + deltaMs;
	const incomingBeat = nearestBeat(m.head, ms - incomingToAxis(m, 0));
	const beats = [nearestBeat(m.tail, ms), incomingBeat === null ? null : incomingToAxis(m, incomingBeat)];
	const near = beats
		.filter((b) => b !== null)
		.sort((a, b) => Math.abs(a - ms) - Math.abs(b - ms))[0];
	if (near !== undefined && Math.abs(near - ms) < snapMs) ms = near;
	const round = (v: number) => Math.round(v * 10_000) / 10_000;
	const t = clamp((ms - start) / m.durationMs, curve[index - 1]?.t ?? 0, curve[index + 1]?.t ?? 1);
	const joint = index === (outgoing ? 0 : 2);
	const point = { t: round(t), v: joint ? 1 : round(clamp(curve[index].v + deltaV, 0, 1)) };
	return curve.map((p, i) => (i === index ? point : p)) as Curve;
}

/** The point of a curve drawn between `top` and `top + height` that is within `radius` of (x, y). */
export function pointAt(
	m: Timeline,
	curve: Curve,
	v: View,
	x: number,
	y: number,
	top: number,
	height: number,
	radius: number
): number | null {
	const distance = (p: CurvePoint) =>
		Math.hypot(axisToX(v, transitionStart(m) + p.t * m.durationMs) - x, top + height * (1 - p.v) - y);
	const nearest = [0, 1, 2].sort((a, b) => distance(curve[a]) - distance(curve[b]))[0];
	return distance(curve[nearest]) <= radius ? nearest : null;
}
