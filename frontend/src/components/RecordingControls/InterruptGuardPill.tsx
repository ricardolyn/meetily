'use client';

import { useEffect, useRef, useState } from 'react';
import { Hand } from 'lucide-react';
import { toast } from 'sonner';
import { interruptGuardService } from '@/services/interruptGuardService';

interface Props {
  /** True while a recording is active; pill is hidden otherwise. */
  isRecording: boolean;
}

const FLASH_MS = 600;

/**
 * Recording-bar switch for the interrupt guard: plays the nudge tone,
 * flashes on a nudge, and shows the count and the muted state.
 */
export function InterruptGuardPill({ isRecording }: Props) {
  const [enabled, setEnabled] = useState(true);
  const [muteAllowed, setMuteAllowed] = useState(true);
  const [device, setDevice] = useState('');
  const [count, setCount] = useState(0);
  const [muted, setMuted] = useState(false);
  const [flashing, setFlashing] = useState(false);
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // WebKit only starts audio after a user gesture; any click in the app
  // (e.g. the record button) unlocks the nudge tone.
  useEffect(() => {
    const unlock = () => interruptGuardService.unlockAudio();
    window.addEventListener('pointerdown', unlock);
    return () => window.removeEventListener('pointerdown', unlock);
  }, []);

  // Push the remembered setting to the backend, even before a recording.
  useEffect(() => {
    interruptGuardService
      .loadEnabled()
      .then((value) => {
        setEnabled(value);
        return interruptGuardService.setEnabled(value);
      })
      .catch((error) => console.error('[InterruptGuard] Failed to load setting:', error));
  }, []);

  useEffect(() => {
    const unlistenP = interruptGuardService.listen((event) => {
      switch (event.type) {
        case 'started':
          setMuteAllowed(event.mute_allowed);
          setDevice(event.device);
          setCount(0);
          setMuted(false);
          break;
        case 'nudge':
          setCount(event.count);
          interruptGuardService.playTone();
          setFlashing(true);
          if (flashTimer.current) clearTimeout(flashTimer.current);
          flashTimer.current = setTimeout(() => setFlashing(false), FLASH_MS);
          break;
        case 'muted':
          setCount(event.count);
          setMuted(true);
          break;
        case 'unmuted':
          setMuted(false);
          break;
        case 'mute_failed':
          toast.error(`Couldn't mute your microphone, so you'll only get nudges: ${event.message}`);
          break;
        case 'restore_failed':
          setMuted(true);
          toast.error(
            `Couldn't unmute your microphone. Unmute it in System Settings ▸ Sound ▸ Input. (${event.message})`,
            { duration: Infinity },
          );
          break;
      }
    });
    return () => {
      unlistenP.then((unlisten) => unlisten());
      if (flashTimer.current) clearTimeout(flashTimer.current);
    };
  }, []);

  if (!isRecording) return null;

  const toggle = () => {
    const next = !enabled;
    setEnabled(next);
    if (!next) setMuted(false);
    interruptGuardService
      .setEnabled(next)
      .catch((error) => toast.error(`Couldn't change the interrupt guard: ${error}`));
  };

  const label = muted ? 'Muted — let them finish' : 'Let others talk';
  const mode = muteAllowed
    ? 'Nudges you when you talk over someone; mutes you after 2 seconds of it'
    : 'Nudge only: no headphones (sound from speakers would look like you talking)';
  const title = device ? `${mode}. Microphone: ${device}` : mode;

  let style = 'bg-white text-gray-600 border-gray-200 hover:bg-gray-50';
  if (enabled && muted) style = 'bg-red-600 text-white border-red-600';
  else if (enabled) style = 'bg-green-50 text-green-700 border-green-200';
  const ring = flashing ? 'ring-2 ring-red-500 ring-offset-1' : '';

  return (
    <button
      onClick={toggle}
      className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium border transition-shadow ${style} ${ring}`}
      title={title}
      aria-pressed={enabled}
    >
      <Hand className="w-3.5 h-3.5" />
      <span>
        {label}
        {enabled && !muteAllowed && !muted ? ' · nudge' : ''}
      </span>
      {count > 0 && (
        <span className="rounded-full bg-red-100 text-red-700 px-1.5 text-[10px] leading-4">
          {count}
        </span>
      )}
    </button>
  );
}
