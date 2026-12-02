'use client';

import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { MicOff } from 'lucide-react';
import { toast } from 'sonner';
import { interruptGuardService } from '@/services/interruptGuardService';

const POLL_MS = 1000;

interface BackendRecordingState {
  is_recording: boolean;
  active_duration: number | null;
}

/**
 * Top strip of the floating panel: whether Meetily is recording (with the
 * elapsed time) and whether the interrupt guard has muted the mic. The
 * floating window is what stays visible while the call app is in front.
 */
export function CallStatusStrip() {
  const [recording, setRecording] = useState(false);
  const [seconds, setSeconds] = useState(0);
  const [muted, setMuted] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      try {
        const state = await invoke<BackendRecordingState>('get_recording_state');
        if (cancelled) return;
        setRecording(state.is_recording);
        setSeconds(Math.floor(state.active_duration ?? 0));
      } catch (error) {
        console.warn('[CallStatusStrip] Failed to read recording state:', error);
      }
    };
    void poll();
    const timer = setInterval(poll, POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    const unlistenP = interruptGuardService.listen((event) => {
      if (event.type === 'muted' || event.type === 'restore_failed') setMuted(true);
      if (event.type === 'unmuted' || event.type === 'started') setMuted(false);
    });
    return () => {
      unlistenP.then((unlisten) => unlisten());
    };
  }, []);

  const unmute = () => {
    interruptGuardService.unmuteNow().catch((error) => toast.error(`Couldn't unmute: ${error}`));
  };

  return (
    <div className="flex items-center justify-between gap-2 border-b border-gray-200 px-3 py-1.5 text-xs">
      <span className="flex items-center gap-1.5 text-gray-700" role="status">
        <span
          className={`h-2 w-2 rounded-full ${recording ? 'bg-red-500 motion-safe:animate-pulse' : 'bg-gray-400'}`}
          aria-hidden
        />
        {recording ? `Recording · ${formatDuration(seconds)}` : 'Not recording'}
      </span>
      {muted && (
        <button
          onClick={unmute}
          className="inline-flex items-center gap-1 whitespace-nowrap rounded-full bg-red-600 px-2 py-0.5 font-medium text-white hover:bg-red-700 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
        >
          <MicOff className="h-3 w-3" aria-hidden />
          Muted · click to unmute
        </button>
      )}
    </div>
  );
}

function formatDuration(total: number): string {
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const mm = String(minutes).padStart(2, '0');
  const ss = String(secs).padStart(2, '0');
  return hours > 0 ? `${hours}:${mm}:${ss}` : `${mm}:${ss}`;
}
