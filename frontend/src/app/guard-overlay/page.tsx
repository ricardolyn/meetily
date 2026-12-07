'use client';

import { useEffect, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { getCurrentWindow, PhysicalPosition } from '@tauri-apps/api/window';
import { X } from 'lucide-react';
import { toast } from 'sonner';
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
const POSITION_KEY = 'guardOverlayPosition';

interface Flash {
  message: TipMessage;
  id: number;
}

/**
 * The centre-screen alert window (transparent, always on top). Shows a big
 * red banner while muted, a red bar during listen mode, and flashes nudges
 * and coaching tips. While something shows it takes clicks, so it can be
 * dragged (position remembered) and dismissed; otherwise clicks pass through.
 */
export default function GuardOverlayPage() {
  const [snapshot, setSnapshot] = useState<CoachSnapshot | null>(null);
  const [flash, setFlash] = useState<Flash | null>(null);
  const [mutedDismissed, setMutedDismissed] = useState(false);
  const [listenDismissed, setListenDismissed] = useState(false);
  const lastTipId = useRef(0);
  const warnedSpeakers = useRef(false);
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useTransparentPage();
  useRememberedPosition();

  useEffect(() => {
    const show = (message: TipMessage, ms: number) => {
      setFlash({ message, id: Date.now() });
      if (flashTimer.current) clearTimeout(flashTimer.current);
      flashTimer.current = setTimeout(() => setFlash(null), ms);
    };

    const unlisten = interruptGuardService.listenCoach(async (next) => {
      setSnapshot(next);
      // A new mute or listen mode shows again even if the last was dismissed.
      if (!next.muted) setMutedDismissed(false);
      if (next.listenModeLeftMs === null) setListenDismissed(false);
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

  const showMuted = (snapshot?.muted ?? false) && !mutedDismissed;
  const showFlash = !showMuted && flash !== null;
  const showListen =
    (snapshot?.listenModeLeftMs ?? null) !== null && !snapshot?.muted && !listenDismissed;
  const visible = showMuted || showFlash || showListen;

  // Take clicks only while something is on screen.
  useEffect(() => {
    getCurrentWindow()
      .setIgnoreCursorEvents(!visible)
      .catch((e) => console.warn('[GuardOverlay] click-through toggle failed:', e));
  }, [visible]);

  const unmute = () => {
    interruptGuardService.unmuteNow().catch((e) => toast.error(`Couldn't unmute: ${e}`));
  };

  return (
    <div className="flex h-screen w-screen flex-col items-center justify-center gap-3 p-4">
      <AnimatePresence>
        {showMuted && (
          <Banner
            key="muted"
            message={{
              title: "YOU'RE MUTED",
              detail: 'You talked over them. Let them finish: you come back when they stop.',
              tone: 'red',
            }}
            big
            onDismiss={() => setMutedDismissed(true)}
            action={{ label: 'Unmute now', onClick: unmute }}
          />
        )}
        {showFlash && flash && (
          <Banner key={flash.id} message={flash.message} onDismiss={() => setFlash(null)} />
        )}
      </AnimatePresence>
      {showListen && (
        <div
          data-tauri-drag-region
          className="flex cursor-move items-center gap-3 rounded-full bg-red-600/90 py-1.5 pl-4 pr-2 text-base font-bold text-white shadow-lg"
        >
          <span data-tauri-drag-region>LISTEN MODE · let them finish</span>
          <DismissButton onClick={() => setListenDismissed(true)} light />
        </div>
      )}
    </div>
  );
}

/** The window is transparent; so must the page be. */
function useTransparentPage() {
  useEffect(() => {
    document.documentElement.style.background = 'transparent';
    document.body.style.background = 'transparent';
  }, []);
}

/** Put the window where the user last dragged it, and remember moves. */
function useRememberedPosition() {
  useEffect(() => {
    const window = getCurrentWindow();
    try {
      const saved = localStorage.getItem(POSITION_KEY);
      if (saved) {
        const { x, y } = JSON.parse(saved) as { x: number; y: number };
        window.setPosition(new PhysicalPosition(x, y)).catch(() => {});
      }
    } catch {
      // No saved position (or unreadable): stay centred.
    }
    const unlisten = window.onMoved(({ payload }) => {
      try {
        localStorage.setItem(POSITION_KEY, JSON.stringify({ x: payload.x, y: payload.y }));
      } catch {
        // Not remembered this time; nothing else depends on it.
      }
    });
    return () => {
      unlisten.then((u) => u());
    };
  }, []);
}

const TONE: Record<TipMessage['tone'], string> = {
  red: 'bg-red-600/95 text-white',
  amber: 'bg-amber-400/95 text-gray-950',
  green: 'bg-green-600/95 text-white',
};

function Banner({
  message,
  big = false,
  onDismiss,
  action,
}: {
  message: TipMessage;
  big?: boolean;
  onDismiss: () => void;
  action?: { label: string; onClick: () => void };
}) {
  const light = message.tone !== 'amber';
  return (
    <motion.div
      initial={{ opacity: 0, scale: 0.9 }}
      animate={{ opacity: 1, scale: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.15 }}
      data-tauri-drag-region
      className={`relative w-full cursor-move rounded-2xl px-10 py-5 text-center shadow-2xl ${TONE[message.tone]}`}
      role="alert"
    >
      <div className="absolute right-2 top-2">
        <DismissButton onClick={onDismiss} light={light} />
      </div>
      <p data-tauri-drag-region className={`${big ? 'text-5xl' : 'text-4xl'} font-extrabold tracking-tight`}>
        {message.title}
      </p>
      <p data-tauri-drag-region className="mt-2 text-xl font-medium">
        {message.detail}
      </p>
      {action && (
        <button
          type="button"
          onClick={action.onClick}
          className="mt-3 rounded-lg bg-white/20 px-4 py-1.5 text-base font-semibold hover:bg-white/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white"
        >
          {action.label}
        </button>
      )}
    </motion.div>
  );
}

function DismissButton({ onClick, light }: { onClick: () => void; light: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label="Dismiss alert"
      title="Dismiss"
      className={`rounded-full p-1.5 focus-visible:outline-none focus-visible:ring-2 ${
        light ? 'hover:bg-white/20 focus-visible:ring-white' : 'hover:bg-black/10 focus-visible:ring-gray-900'
      }`}
    >
      <X className="h-5 w-5" aria-hidden />
    </button>
  );
}
