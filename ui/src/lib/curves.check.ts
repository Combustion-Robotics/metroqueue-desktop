// Self-check for the transition editor's curves (`curves.ts`):
//
//     node --experimental-strip-types ui/src/lib/curves.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import type { MixAnalysis, TransitionStyle } from './api';
import { applyPreset, curvesOf, dragPoint, pointAt, PRESETS, presetOf, TABS, type Curve } from './curves.ts';
import type { Timeline } from './timeline.ts';

function eq(got: unknown, want: unknown, what: string): void {
	if (JSON.stringify(got) !== JSON.stringify(want))
		throw new Error(`FAIL: ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
}

const beats = { bpm: 120, bpmConfidence: 0.9, beatPhaseMs: 0 } as MixAnalysis;
const m = {
	fromMs: 200_000,
	endMs: 190_000,
	durationMs: 10_000,
	startMs: 0,
	tail: beats,
	head: null
} as Timeline;
const curve: Curve = [
	{ t: 0, v: 1 },
	{ t: 0.4, v: 0.5 },
	{ t: 0.8, v: 0 }
];

// --- dragging (the overlap is 10 s, so 0.1 is a second)
eq(dragPoint(m, curve, 1, 1_000, -0.2, true, 0)[1], { t: 0.5, v: 0.3 }, 'a point follows the pointer');
eq(dragPoint(m, curve, 1, 1_130, 0, true, 200)[1], { t: 0.5, v: 0.5 }, 'and snaps to a beat');
eq(dragPoint(m, curve, 1, 9_000, 2, true, 0)[1], { t: 0.8, v: 1 }, 'between its neighbours');
eq(dragPoint(m, curve, 1, -9_000, -2, true, 0)[1], { t: 0, v: 0 }, 'on both sides');
eq(dragPoint(m, curve, 2, 9_000, 0, true, 0)[2].t, 1, 'and within the overlap');
eq(dragPoint(m, curve, 0, 1_000, -0.5, true, 0)[0], { t: 0.1, v: 1 }, 'the outgoing song starts untouched');
eq(dragPoint(m, curve, 2, 0, 0, false, 0)[2].v, 1, 'the incoming song ends untouched');

// --- taking hold: x at 1 px per 10 ms from the start of the overlap, y down from the top
const v = { startMs: 180_000, pxPerMs: 0.1 };
eq(pointAt(m, curve, v, 400, 52, 0, 100, 14), 1, 'close to the middle point');
eq(pointAt(m, curve, v, 600, 50, 0, 100, 14), null, 'on the line, but on no point');

// --- presets
const styles: TransitionStyle[] = ['FADE', 'FILTER', 'ECHO', 'RISE', 'CUT'];
for (const style of styles)
	for (const tab of TABS) {
		const curves = curvesOf(style);
		eq(PRESETS[tab].filter((p) => p.id === presetOf(tab, curves)).length, 1, `${style} is a ${tab} preset`);
	}
for (const tab of TABS)
	for (const p of PRESETS[tab]) {
		const curves = applyPreset(tab, p.id, curvesOf('FILTER'));
		eq(presetOf(tab, curves), p.id, `${tab} ${p.id} is recognised`);
		for (const c of Object.values(curves.outgoing) as Curve[]) eq(c[0].v, 1, `${p.id} starts untouched`);
		for (const c of Object.values(curves.incoming) as Curve[]) eq(c[2].v, 1, `${p.id} ends untouched`);
	}
const swapped = applyPreset('eq', 'bass_swap', curvesOf('FADE'));
eq(swapped.outgoing.volume, curvesOf('FADE').outgoing.volume, 'a preset leaves the other tabs alone');

console.log('ok');
