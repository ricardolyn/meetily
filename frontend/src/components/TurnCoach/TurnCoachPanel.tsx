'use client';

import { useEffect, useState } from 'react';
import { MicOff } from 'lucide-react';
import { toast } from 'sonner';
import { interruptGuardService } from '@/services/interruptGuardService';
import {
  clock,
  eventLabel,
  tipMessage,
  type CoachSnapshot,
  type Tone,
} from '@/lib/turnCoachText';

const TONE_CARD: Record<Tone, string> = {
  red: 'bg-red-50 border-red-300 text-red-800',
  amber: 'bg-amber-50 border-amber-300 text-amber-900',
  green: 'bg-green-50 border-green-300 text-green-800',
};

interface Props {
  tabs: React.ReactNode;
  /** From context in the main window; omitted in the floating window. */
  snapshot?: CoachSnapshot | null;
}

/** Live turn-taking coaching: the tip that matters now, and the numbers. */
export function TurnCoachPanel({ tabs, snapshot }: Props) {
  const own = useOwnSnapshot(snapshot === undefined);
  const s = snapshot === undefined ? own : snapshot;

  return (
    <div className="flex flex-col h-full text-sm">
      <header className="flex items-center gap-2 px-3 py-2 border-b border-gray-200 bg-gray-50">
        <div className="flex-1 min-w-0">{tabs}</div>
      </header>
      <div className="flex-1 overflow-y-auto p-3 space-y-4">
        {s ? <SnapshotView s={s} /> : <p className="text-xs italic text-gray-500">Starts when the recording hears both sides.</p>}
      </div>
    </div>
  );
}

/** The floating window has no context, so it listens itself. */
function useOwnSnapshot(active: boolean): CoachSnapshot | null {
  const [snapshot, setSnapshot] = useState<CoachSnapshot | null>(null);
  useEffect(() => {
    if (!active) return;
    const unlisten = interruptGuardService.listenCoach(setSnapshot);
    return () => {
      unlisten.then((u) => u());
    };
  }, [active]);
  return snapshot;
}

function SnapshotView({ s }: { s: CoachSnapshot }) {
  return (
    <>
      <TipCard s={s} />
      <LiveLine s={s} />
      <TalkShare s={s} />
      <Counts s={s} />
      {!s.muteAllowed && (
        <p className="text-xs text-gray-600">
          Not muting this call: sound is on speakers (or muting is off). Use headphones so the
          guard can mute you.
        </p>
      )}
      <History s={s} />
    </>
  );
}

function TipCard({ s }: { s: CoachSnapshot }) {
  if (!s.tip) {
    return (
      <div className="rounded-lg border border-gray-200 bg-white p-3" role="status">
        <p className="font-semibold text-gray-800">All good</p>
        <p className="text-gray-600">Keep listening and leave a pause before you reply.</p>
      </div>
    );
  }
  const message = tipMessage(s.tip);
  return (
    <div className={`rounded-lg border p-3 ${TONE_CARD[message.tone]}`} role="status">
      <p className="text-base font-semibold">{message.title}</p>
      <p>{message.detail}</p>
      {s.muted && (
        <button
          type="button"
          onClick={() =>
            interruptGuardService.unmuteNow().catch((e) => toast.error(`Couldn't unmute: ${e}`))
          }
          className="mt-2 inline-flex items-center gap-1 rounded-md bg-red-600 px-2 py-1 text-xs font-medium text-white hover:bg-red-700 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
        >
          <MicOff className="h-3.5 w-3.5" aria-hidden />
          Unmute now
        </button>
      )}
    </div>
  );
}

function LiveLine({ s }: { s: CoachSnapshot }) {
  const who: Record<CoachSnapshot['speaking'], string> = {
    nobody: 'Quiet',
    me: "You're talking",
    them: "They're talking",
    both: "You're both talking",
  };
  return (
    <div className="space-y-1 text-gray-700">
      <p className={s.speaking === 'both' ? 'font-semibold text-red-700' : 'font-medium'}>
        {who[s.speaking]} · {clock(s.speakingMs)}
      </p>
      <p className="text-gray-600">
        {s.sinceYouSpokeMs === null
          ? "You haven't spoken yet."
          : s.speaking === 'me' || s.speaking === 'both'
            ? `You've had the floor for ${clock(s.yourFloorMs ?? 0)}.`
            : `You last spoke ${clock(s.sinceYouSpokeMs)} ago.`}
      </p>
    </div>
  );
}

function TalkShare({ s }: { s: CoachSnapshot }) {
  if (s.yourSharePct === null) {
    return <p className="text-xs text-gray-500">Talk share appears after 30s of conversation.</p>;
  }
  const pct = s.yourSharePct;
  return (
    <div>
      <div className="mb-1 flex justify-between text-xs text-gray-600">
        <span>You {pct}%</span>
        <span>Them {100 - pct}%</span>
      </div>
      <div
        className="h-2 w-full overflow-hidden rounded-full bg-gray-200"
        role="img"
        aria-label={`You've done ${pct}% of the talking`}
      >
        <div
          className={`h-2 ${pct >= 60 ? 'bg-amber-500' : 'bg-blue-600'}`}
          style={{ width: `${pct}%` }}
        />
      </div>
    </div>
  );
}

function Counts({ s }: { s: CoachSnapshot }) {
  return (
    <p className="text-gray-700">
      Interruptions: <span className="font-semibold">{s.recentInterruptions}</span> in the last 5
      min · {s.interruptions} this call
      {s.listenModeLeftMs !== null && (
        <span className="ml-1 font-semibold text-red-700">
          · Listen mode {clock(s.listenModeLeftMs)}
        </span>
      )}
    </p>
  );
}

function History({ s }: { s: CoachSnapshot }) {
  if (s.events.length === 0) return null;
  return (
    <div>
      <p className="mb-1 text-xs font-medium uppercase tracking-wide text-gray-600">Recent</p>
      <ul className="space-y-1">
        {s.events.map((event) => (
          <li key={`${event.atMs}-${event.kind}`} className="flex gap-2 text-gray-700">
            <span className="w-12 shrink-0 tabular-nums text-gray-500">{clock(event.atMs)}</span>
            <span>{eventLabel(event.kind, event.ms)}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
