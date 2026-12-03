/**
 * Turn-taking coach: the snapshot the backend sends ("turn-coach" event)
 * and the words the tab and the centre-screen alert use for it.
 */

/** Mirrors Rust `turn_coach::Tip`. */
export type Tip =
  | { kind: 'muted' }
  | { kind: 'listen_mode'; left_ms: number }
  | { kind: 'talked_over' }
  | { kind: 'cut_off'; ms: number }
  | { kind: 'interjection'; ms: number; recent: number }
  | { kind: 'jumped_in'; gap_ms: number; recent: number }
  | { kind: 'floor'; secs: number; strong: boolean }
  | { kind: 'talk_share'; pct: number }
  | { kind: 'nice' };

export type EventKind =
  | 'talked_over'
  | 'cut_off'
  | 'interjection'
  | 'jumped_in'
  | 'muted'
  | 'listen_mode';

/** Mirrors Rust `turn_coach::CoachSnapshot`. */
export interface CoachSnapshot {
  elapsedMs: number;
  speaking: 'nobody' | 'me' | 'them' | 'both';
  speakingMs: number;
  sinceYouSpokeMs: number | null;
  yourFloorMs: number | null;
  yourTalkMs: number;
  theirTalkMs: number;
  yourSharePct: number | null;
  interruptions: number;
  recentInterruptions: number;
  listenModeLeftMs: number | null;
  muted: boolean;
  muteAllowed: boolean;
  tip: Tip | null;
  tipId: number;
  events: { atMs: number; kind: EventKind; ms: number }[];
}

export type Tone = 'red' | 'amber' | 'green';

export interface TipMessage {
  title: string;
  detail: string;
  tone: Tone;
}

const seconds = (ms: number) => `${(ms / 1000).toFixed(1)}s`;

const recentNote = (recent: number) =>
  recent > 1 ? ` That's ${recent} interruptions in 5 minutes.` : '';

/** What to tell the user for a tip. */
export function tipMessage(tip: Tip): TipMessage {
  switch (tip.kind) {
    case 'muted':
      return {
        title: "You're muted",
        detail: "You talked over them. Let them finish; you'll be unmuted when they stop.",
        tone: 'red',
      };
    case 'listen_mode':
      return {
        title: `Listen mode · ${clock(tip.left_ms)}`,
        detail: 'Too many interruptions. Let them finish: talking over them now mutes you at once.',
        tone: 'red',
      };
    case 'talked_over':
      return { title: "You're talking over them", detail: 'Stop and let them finish.', tone: 'amber' };
    case 'cut_off':
      return {
        title: 'You cut them off',
        detail: `They stopped ${seconds(tip.ms)} after you started. Let them finish their point.`,
        tone: 'amber',
      };
    case 'interjection':
      return {
        title: 'Hold the comments',
        detail: `You said something over them.${recentNote(tip.recent)} Save it for when they finish.`,
        tone: 'amber',
      };
    case 'jumped_in':
      return {
        title: 'Wait a beat',
        detail: `You came in ${seconds(tip.gap_ms)} after they stopped.${recentNote(tip.recent)} Pause before you reply.`,
        tone: 'amber',
      };
    case 'floor':
      return {
        title: tip.strong
          ? `You've had the floor for ${clock(tip.secs * 1000)}`
          : `You've been talking for ${clock(tip.secs * 1000)}`,
        detail: 'Check in: ask them a question and listen.',
        tone: 'amber',
      };
    case 'talk_share':
      return {
        title: `You've done ${tip.pct}% of the talking`,
        detail: 'Ask them something and let them talk.',
        tone: 'amber',
      };
    case 'nice':
      return { title: 'Nice: you let them finish', detail: 'Keep leaving that pause.', tone: 'green' };
  }
}

const EVENT_LABELS: Record<EventKind, string> = {
  talked_over: 'Talked over them',
  cut_off: 'Cut them off',
  interjection: 'Comment over them',
  jumped_in: 'Jumped in',
  muted: 'Muted',
  listen_mode: 'Listen mode',
};

/** One line in the history list, e.g. "Jumped in · 0.3s after they stopped". */
export function eventLabel(kind: EventKind, ms: number): string {
  const label = EVENT_LABELS[kind];
  switch (kind) {
    case 'jumped_in':
      return `${label} · ${seconds(ms)} after they stopped`;
    case 'cut_off':
      return `${label} · they stopped after ${seconds(ms)}`;
    case 'interjection':
      return `${label} · ${seconds(ms)}`;
    default:
      return label;
  }
}

/** m:ss (or h:mm:ss). */
export function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
}
