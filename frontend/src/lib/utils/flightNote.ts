// FireDrone: the AI note on a flight, written in FireDrone Fleet from the
// flight's numbers, flags and changes and checked there against the data
// (server: --notes-url / FLIGHT_REVIEW_NOTES_URL, GET /api/logs/{id}/note).
// Shown by FlightNotePanel.svelte; a log without a note shows nothing.

export interface NoteEvidence {
	label: string;
	value: string;
	more: string;
}

export interface NoteFinding {
	title: string;
	severity: string;
	confidence: string;
	explanation: string;
	check: string;
	evidence: NoteEvidence[];
}

export interface NoteSuggestion {
	parameter: string;
	current: string;
	suggested: string;
	reason: string;
	confidence: string;
}

export interface FlightNote {
	verdict: string;
	verdict_text: string;
	headline: string;
	findings: NoteFinding[];
	suggestions: NoteSuggestion[];
	model: string;
	written_at: number;
	url: string | null;
}

/** What the server sent as a note, or null if it isn't one (no note, an older server, an error page). */
export function asFlightNote(body: unknown): FlightNote | null {
	if (!body || typeof body !== 'object' || Array.isArray(body)) return null;
	const b = body as Record<string, unknown>;
	if (typeof b.verdict !== 'string' || typeof b.headline !== 'string' || !b.headline) return null;
	const list = (v: unknown) => (Array.isArray(v) ? v.filter((x) => x && typeof x === 'object') : []);
	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	return {
		verdict: b.verdict,
		verdict_text: text(b.verdict_text) || b.verdict.replaceAll('_', ' '),
		headline: b.headline,
		findings: list(b.findings).map((f) => ({
			title: text(f.title),
			severity: text(f.severity),
			confidence: text(f.confidence),
			explanation: text(f.explanation),
			check: text(f.check),
			evidence: list(f.evidence).map((e) => ({ label: text(e.label), value: text(e.value), more: text(e.more) })),
		})),
		suggestions: list(b.suggestions).map((s) => ({
			parameter: text(s.parameter),
			current: text(s.current),
			suggested: text(s.suggested),
			reason: text(s.reason),
			confidence: text(s.confidence),
		})),
		model: text(b.model),
		written_at: typeof b.written_at === 'number' ? b.written_at : 0,
		url: typeof b.url === 'string' && /^https?:\/\//.test(b.url) ? b.url : null,
	};
}

/** The note on a log, or null. Never throws: a note is an extra, the page works without it. */
export async function getFlightNote(logId: string): Promise<FlightNote | null> {
	try {
		const res = await fetch(`/api/logs/${encodeURIComponent(logId)}/note`);
		return res.ok ? asFlightNote(await res.json()) : null;
	} catch {
		return null;
	}
}

/** Badge colors for a verdict, as the summary header's diagnostics use them. */
export function verdictStyle(verdict: string): string {
	if (verdict === 'problem') return 'bg-red-50 text-red-700 ring-1 ring-red-600/20';
	if (verdict === 'worth_a_look') return 'bg-amber-50 text-amber-700 ring-1 ring-amber-600/20';
	return 'bg-green-50 text-green-700 ring-1 ring-green-600/20';
}

/** One finding's evidence as a line: "Longest gap in visual odometry: 8198 ms (usually 120 ms)". */
export function evidenceText(e: NoteEvidence): string {
	return e.label + (e.value ? `: ${e.value}` : '') + (e.more ? ` (${e.more})` : '');
}
