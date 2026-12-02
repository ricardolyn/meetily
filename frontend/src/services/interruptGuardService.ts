/**
 * Interrupt guard: the on/off switch (remembered in the app store and
 * pushed to the backend), "unmute now", and the guard's events. Sounds are
 * played by the backend, so they work while Meetily is in the background.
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

  /** Unmute right away, leaving the guard on. */
  async unmuteNow(): Promise<void> {
    await invoke('interrupt_guard_unmute_now');
  },

  listen(callback: (event: GuardEvent) => void): Promise<() => void> {
    return listen<GuardEvent>(EVENT, (event) => callback(event.payload));
  },
};
