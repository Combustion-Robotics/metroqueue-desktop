// Self-check for the transition editor's timeline (`timeline.ts`):
//
//     node --experimental-strip-types ui/src/lib/timeline.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import type { MixAnalysis } from './api';
import {
	axisToX,
	drag,
	fit,
	formatPosition,
	hitTest,
	incomingToAxis,
	keyLabel,
	nearestBeat,
	pan,
	transitionStart,
	zoom,
	type Timeline
} from './timeline.ts';

function eq(got: unknown, want: unknown, what: string): void {
	if (JSON.stringify(got) !== JSON.stringify(want))
		throw new Error(`FAIL: ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
}

const analysis = (bpm: number, beatPhaseMs: number): MixAnalysis => ({
	trackDurationMs: 200_000,
	bpm,
	bpmConfidence: 0.9,
	beatPhaseMs,
	endOfAudioMs: 198_000,
	musicalKey: null,
	waveform: null
});
const m: Timeline = {
	fromMs: 200_000,
	toMs: 180_000,
	endMs: 198_000,
	durationMs: 8_000,
	startMs: 1_000,
	cut: false,
	tail: analysis(120, 170_000),
	head: analysis(120, 100),
	autoEndMs: 198_000,
	autoStartMs: 0
};

// --- axis and beats
eq(transitionStart(m), 190_000, 'the overlap ends where the outgoing song does');
eq(incomingToAxis(m, 1_000), 190_000, 'the incoming song starts at the transition');
eq(nearestBeat(m.tail, 190_260), 190_500, 'nearest beat');
eq(nearestBeat({ ...m.tail!, bpmConfidence: 0.2 }, 190_260), null, 'no beats without a clear tempo');

// --- dragging
eq(drag(m, 'end', -3_130, 0), { endMs: 194_870 }, 'free drag of the end');
eq(drag(m, 'end', -3_130, 200), { endMs: 195_000 }, 'the end snaps to a beat');
eq(drag(m, 'end', 9_000, 0), { endMs: 200_000 }, 'the end stays within the song');
eq(drag(m, 'end', -500_000, 0), { endMs: 8_000 }, 'and leaves room for the overlap');
eq(drag(m, 'start', 60, 200), { durationMs: 8_000 }, 'the start snaps to a beat');
eq(drag(m, 'start', -60_000, 0), { durationMs: 16_000 }, 'longest overlap');
eq(drag(m, 'start', 60_000, 0), { durationMs: 1_000 }, 'shortest overlap');
eq(drag(m, 'incoming', 400, 0), { startMs: 600 }, 'the incoming song moves with the pointer');
eq(drag(m, 'incoming', 380, 60), { startMs: 600 }, 'its beats snap onto the outgoing ones');
eq(drag(m, 'incoming', 5_000, 0), { startMs: 0 }, 'not before its start');
eq(drag(m, 'incoming', -500_000, 0), { startMs: 179_000 }, 'nor past its end');
eq(drag(m, 'pan', 400, 0), {}, 'panning edits nothing');

// --- view
const v = fit(m, 800);
eq(Math.round(axisToX(v, 194_000)), 400, 'fit centres the overlap');
eq(hitTest(m, v, axisToX(v, 190_005), false, 12), 'start', 'start handle');
eq(hitTest(m, v, axisToX(v, 198_005), false, 12), 'end', 'end handle');
eq(hitTest(m, v, 400, false, 12), 'pan', 'between the handles');
eq(hitTest(m, v, axisToX(v, 190_000), true, 12), 'incoming', 'the whole lower lane moves the song');
eq(hitTest({ ...m, cut: true, durationMs: 0 }, v, axisToX(v, 198_000), false, 12), 'end', 'a cut has one handle');
const z = zoom(v, m, 800, 2, 300);
eq(Math.round(z.startMs + 300 / z.pxPerMs), Math.round(v.startMs + 300 / v.pxPerMs), 'zoom keeps the pointer in place');
eq(800 / zoom(v, m, 800, 1e9, 0).pxPerMs, 2_000, 'closest zoom');
eq(pan(v, m, 800, -1e9).startMs, 150_000, 'panning stops a little before the waveform');

// --- labels
eq(formatPosition(185_449), '3:05.4', 'position');
eq(formatPosition(59_960), '1:00.0', 'rounding carries');
eq(keyLabel({ tonic: 9, minor: true, confidence: 1 }), { name: 'Am', code: '8A' }, 'A minor');
eq(keyLabel({ tonic: 7, minor: false, confidence: 1 }), { name: 'G', code: '9B' }, 'G major');
eq(keyLabel({ tonic: 7, minor: false, confidence: 0.1 }), null, 'an unclear key has no label');

console.log('ok');
