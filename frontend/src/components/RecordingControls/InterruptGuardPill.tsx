'use client';

import { useEffect, useRef, useState } from 'react';
import { Hand, MicOff } from 'lucide-react';
import { toast } from 'sonner';
import { interruptGuardService } from '@/services/interruptGuardService';

interface Props {
  /** True while a recording is active; pill is hidden otherwise. */
  isRecording: boolean;
}

const FLASH_MS = 600;

/**
 * Recording-bar switch for the interrupt guard. Shows the count and the
 * muted state, and flashes on a nudge (the backend plays the sounds).
 * Clicking while muted unmutes once; otherwise it turns the guard on/off.
 */
export function InterruptGuardPill({ isRecording }: Props) {
  const [enabled, setEnabled] = useState(true);
  const [muteAllowed, setMuteAllowed] = useState(true);
  const [device, setDevice] = useState('');
  const [count, setCount] = useState(0);
  const [muted, setMuted] = useState(false);
  const [flashing, setFlashing] = useState(false);
  const [announcement, setAnnouncement] = useState('');
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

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
          setAnnouncement('');
          break;
        case 'nudge':
          setCount(event.count);
          setAnnouncement(`Let them finish. ${plural(event.count)} this call.`);
          setFlashing(true);
          if (flashTimer.current) clearTimeout(flashTimer.current);
          flashTimer.current = setTimeout(() => setFlashing(false), FLASH_MS);
          break;
        case 'muted':
          setCount(event.count);
          setMuted(true);
          setAnnouncement('Microphone muted. Let them finish.');
          break;
        case 'unmuted':
          setMuted(false);
          setAnnouncement('Microphone unmuted.');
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

  const isMuted = enabled && muted;

  const onClick = () => {
    if (isMuted) {
      interruptGuardService
        .unmuteNow()
        .catch((error) => toast.error(`Couldn't unmute: ${error}`));
      return;
    }
    const next = !enabled;
    setEnabled(next);
    interruptGuardService
      .setEnabled(next)
      .catch((error) => toast.error(`Couldn't change the interrupt guard: ${error}`));
  };

  const detail = muteAllowed
    ? 'Nudges you when you talk over someone and mutes you after 2 seconds of it'
    : 'Nudge only: sound is coming from speakers, which the mic would pick up';
  const action = isMuted ? 'Click to unmute now.' : `Click to turn ${enabled ? 'off' : 'on'}.`;
  const title = `${detail}. ${action}${device ? ` Microphone: ${device}` : ''}`;

  let style = 'bg-white text-gray-600 border-gray-200 hover:bg-gray-50';
  if (isMuted) style = 'bg-red-600 text-white border-red-600 hover:bg-red-700';
  else if (enabled) style = 'bg-green-50 text-green-700 border-green-200';
  const ring = flashing ? 'ring-2 ring-red-500 ring-offset-1' : '';

  return (
    <>
      <button
        onClick={onClick}
        className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded-full px-3 py-1 text-xs font-medium border transition-shadow focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 ${style} ${ring}`}
        title={title}
        aria-pressed={enabled}
      >
        {isMuted ? (
          <MicOff className="w-3.5 h-3.5" aria-hidden />
        ) : (
          <Hand className="w-3.5 h-3.5" aria-hidden />
        )}
        <span>Let others talk</span>
        {isMuted && <span>· muted, click to unmute</span>}
        {enabled && !isMuted && !muteAllowed && <span>· no headphones</span>}
        {count > 0 && (
          <span
            className={`rounded-full px-1.5 text-xs leading-4 ${isMuted ? 'bg-white/20' : 'bg-red-100 text-red-700'}`}
            aria-label={plural(count)}
          >
            {count}
          </span>
        )}
      </button>
      <span role="status" aria-atomic="true" className="sr-only">
        {announcement}
      </span>
    </>
  );
}

function plural(count: number): string {
  return `${count} interruption${count === 1 ? '' : 's'}`;
}
