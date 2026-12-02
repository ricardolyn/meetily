/**
 * Interrupt guard: the on/off switch (remembered in the app store and
 * pushed to the backend), its events, and the nudge tone.
 */

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getAppStore } from '@/services/appStore';

/** Mirrors the Rust `interrupt_guard::GuardEvent` enum. */
export type GuardEvent =
  | { type: 'started'; mute_allowed: boolean; device: string }
  | { type: 'nudge'; kind: 'overlap' | 'quick_jump_in'; count: number }
  | { type: 'muted'; count: number }
  | { type: 'unmuted' }
  | { type: 'mute_failed'; message: string }
  | { type: 'restore_failed'; message: string };

const EVENT = 'interrupt-guard';
const STORE_KEY = 'interruptGuardEnabled';

const TONE_HZ = 880;
const TONE_SECONDS = 0.15;
const TONE_GAIN = 0.08;
const TONE_RAMP_SECONDS = 0.01;

let audioContext: AudioContext | null = null;

export const interruptGuardService = {
  async loadEnabled(): Promise<boolean> {
    const store = await getAppStore();
    return (await store.get<boolean>(STORE_KEY)) ?? true;
  },

  async setEnabled(enabled: boolean): Promise<void> {
    const store = await getAppStore();
    await store.set(STORE_KEY, enabled);
    await invoke('set_interrupt_guard_enabled', { enabled });
  },

  listen(callback: (event: GuardEvent) => void): Promise<() => void> {
    return listen<GuardEvent>(EVENT, (event) => callback(event.payload));
  },

  /**
   * Create (or resume) the audio context. WebKit only lets audio start from
   * a user gesture, so call this from a click before the first beep.
   */
  unlockAudio(): void {
    audioContext ??= new AudioContext();
    if (audioContext.state === 'suspended') {
      audioContext.resume().catch((error) => console.warn('[InterruptGuard] Audio resume failed:', error));
    }
  },

  /** A short, quiet beep in the user's ears. */
  playTone(): void {
    interruptGuardService.unlockAudio();
    const ctx = audioContext;
    if (!ctx) return;
    const start = ctx.currentTime;
    const end = start + TONE_SECONDS;

    const oscillator = ctx.createOscillator();
    oscillator.frequency.value = TONE_HZ;
    const gain = ctx.createGain();
    gain.gain.setValueAtTime(0, start);
    gain.gain.linearRampToValueAtTime(TONE_GAIN, start + TONE_RAMP_SECONDS);
    gain.gain.setValueAtTime(TONE_GAIN, end - TONE_RAMP_SECONDS);
    gain.gain.linearRampToValueAtTime(0, end);

    oscillator.connect(gain).connect(ctx.destination);
    oscillator.start(start);
    oscillator.stop(end);
  },
};
