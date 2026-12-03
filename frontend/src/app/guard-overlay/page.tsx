'use client';

import { useEffect, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { interruptGuardService } from '@/services/interruptGuardService';
import { tipMessage, type CoachSnapshot, type Tip, type TipMessage } from '@/lib/turnCoachText';

/** Tips that flash in the middle of the screen, and for how long. */
const FLASH_MS: Partial<Record<Tip['kind'], number>> = {
  talked_over: 2500,
  cut_off: 3000,
  interjection: 3000,
  jumped_in: 3000,
  floor: 4000,
  talk_share: 4000,
};

const SPEAKERS_WARNING_MS = 6000;

interface Flash {
  message: TipMessage;
  id: number;
}

/**
 * The centre-screen alert window (transparent, click-through, always on top).
 * Shows a big red banner while muted, a red bar during listen mode, and
 * flashes nudges and coaching tips. Draws nothing otherwise.
 */
export default function GuardOverlayPage() {
  const [snapshot, setSnapshot] = useState<CoachSnapshot | null>(null);
  const [flash, setFlash] = useState<Flash | null>(null);
  const lastTipId = useRef(0);
  const warnedSpeakers = useRef(false);
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    document.documentElement.style.background = 'transparent';
    document.body.style.background = 'transparent';
  }, []);

  useEffect(() => {
    const show = (message: TipMessage, ms: number) => {
      setFlash({ message, id: Date.now() });
      if (flashTimer.current) clearTimeout(flashTimer.current);
      flashTimer.current = setTimeout(() => setFlash(null), ms);
    };

    const unlisten = interruptGuardService.listenCoach(async (next) => {
      setSnapshot(next);
      if (next.tip && next.tipId !== lastTipId.current) {
        const ms = FLASH_MS[next.tip.kind];
        if (ms) show(tipMessage(next.tip), ms);
      }
      lastTipId.current = next.tipId;

      if (!warnedSpeakers.current && !next.muteAllowed) {
        warnedSpeakers.current = true;
        const settings = await interruptGuardService.loadSettings().catch(() => null);
        if (settings?.mute) {
          show(
            {
              title: 'Not muting this call',
              detail: 'Sound is coming from speakers, so the mic hears them. Use headphones.',
              tone: 'amber',
            },
            SPEAKERS_WARNING_MS,
          );
        }
      }
    });
    return () => {
      unlisten.then((u) => u());
      if (flashTimer.current) clearTimeout(flashTimer.current);
    };
  }, []);

  const muted = snapshot?.muted ?? false;
  const listenLeft = snapshot?.listenModeLeftMs ?? null;

  return (
    <div className="flex h-screen w-screen flex-col items-center justify-center gap-3 p-4">
      <AnimatePresence>
        {muted && (
          <Banner
            key="muted"
            message={{
              title: "YOU'RE MUTED",
              detail: 'You talked over them. Let them finish: you come back when they stop.',
              tone: 'red',
            }}
            big
          />
        )}
        {!muted && flash && <Banner key={flash.id} message={flash.message} />}
      </AnimatePresence>
      {listenLeft !== null && snapshot?.tip?.kind !== 'muted' && (
        <div className="rounded-full bg-red-600/90 px-4 py-1.5 text-base font-bold text-white shadow-lg">
          LISTEN MODE · let them finish
        </div>
      )}
    </div>
  );
}

const TONE: Record<TipMessage['tone'], string> = {
  red: 'bg-red-600/95 text-white',
  amber: 'bg-amber-400/95 text-gray-950',
  green: 'bg-green-600/95 text-white',
};

function Banner({ message, big = false }: { message: TipMessage; big?: boolean }) {
  return (
    <motion.div
      initial={{ opacity: 0, scale: 0.9 }}
      animate={{ opacity: 1, scale: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.15 }}
      className={`w-full rounded-2xl px-8 py-5 text-center shadow-2xl ${TONE[message.tone]}`}
      role="alert"
    >
      <p className={`${big ? 'text-5xl' : 'text-4xl'} font-extrabold tracking-tight`}>
        {message.title}
      </p>
      <p className="mt-2 text-xl font-medium">{message.detail}</p>
    </motion.div>
  );
}
