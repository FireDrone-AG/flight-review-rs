import { describe, it, expect } from 'vitest';
import { asFlightNote, evidenceText, verdictStyle } from '$lib/utils/flightNote';

const NOTE = {
	verdict: 'worth_a_look',
	verdict_text: 'worth a look',
	headline: 'Roll tracking is worse since the gain change.',
	findings: [
		{
			title: 'Roll rate tracking got worse',
			severity: 'look',
			confidence: 'medium',
			explanation: 'The error is above the usual.',
			check: '',
			evidence: [{ label: 'Roll rate error (RMS)', value: '11.5 °/s', more: 'usually 1.1 °/s' }],
		},
	],
	suggestions: [{ parameter: 'MC_ROLLRATE_P', current: '0.2', suggested: '0.15', reason: 'Was better.', confidence: 'low' }],
	model: 'claude-opus-5-5',
	written_at: 1796700000,
	url: 'https://fleet.example.com/drones/fd-0003?tab=logs',
};

describe('asFlightNote', () => {
	it('takes a note as the server sends it', () => {
		expect(asFlightNote(NOTE)).toEqual(NOTE);
	});

	it('is null for what is not a note', () => {
		for (const body of [null, undefined, [], 'no', {}, { verdict: 'problem' }, { verdict: 'problem', headline: '' }, { headline: 'x' }]) {
			expect(asFlightNote(body)).toBeNull();
		}
	});

	it('fills what is missing and drops what is not text', () => {
		const note = asFlightNote({ verdict: 'nothing_notable', headline: 'A flight like the ones before.', findings: [7, { title: 9 }], url: 'javascript:alert(1)' });
		expect(note).toEqual({
			verdict: 'nothing_notable',
			verdict_text: 'nothing notable',
			headline: 'A flight like the ones before.',
			findings: [{ title: '', severity: '', confidence: '', explanation: '', check: '', evidence: [] }],
			suggestions: [],
			model: '',
			written_at: 0,
			url: null,
		});
	});
});

describe('evidenceText', () => {
	it('joins label, value and what is usual', () => {
		expect(evidenceText(NOTE.findings[0].evidence[0])).toBe('Roll rate error (RMS): 11.5 °/s (usually 1.1 °/s)');
		expect(evidenceText({ label: 'A failsafe was triggered', value: '', more: '' })).toBe('A failsafe was triggered');
	});
});

describe('verdictStyle', () => {
	it('is red for a problem, amber for a look, green otherwise', () => {
		expect(verdictStyle('problem')).toContain('red');
		expect(verdictStyle('worth_a_look')).toContain('amber');
		expect(verdictStyle('nothing_notable')).toContain('green');
	});
});
