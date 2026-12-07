/**
 * Interrupt guard: the on/off switch (remembered in the app store and
 * pushed to the backend), "unmute now", and the guard's events. Sounds are
 * played by the backend, so they work while Meetily is in the background.
 */

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getAppStore } from '@/services/appStore';
import type { CoachSnapshot } from '@/lib/turnCoachText';

/** Mirrors the Rust `interrupt_guard::GuardEvent` enum. */
export type GuardEvent =
  | { type: 'started'; mute_allowed: boolean; device: string }
  | {
      type: 'nudge';
      kind: 'overlap' | 'cut_off' | 'quick_jump_in' | 'interjection';
      ms: number;
      recent: number;
      count: number;
    }
  | { type: 'listen_mode'; on: boolean }
  | { type: 'muted'; count: number }
  | { type: 'unmuted' }
  | { type: 'mute_failed'; message: string }
  | { type: 'restore_failed'; message: string };

const EVENT = 'interrupt-guard';
const COACH_EVENT = 'turn-coach';
const STORE_KEY = 'interruptGuardEnabled';
const SETTINGS_KEY = 'interruptGuardSettings';

/** Mirrors Rust `interrupt_guard::GuardSettings`. */
export interface GuardSettings {
  /** Mute the mic at all (off: nudges and coaching only). */
  mute: boolean;
  /** Talking over someone this long mutes you. */
  muteAfterMs: number;
  /** Repeated interruptions start listen mode. */
  listenMode: boolean;
  /** Interruptions within 5 minutes that start listen mode. */
  listenAfter: number;
  /** Holding the floor this long gets a tip. */
  floorWarnSecs: number;
  /** Doing more than this share of the talking gets a tip. */
  shareWarnPct: number;
  soundNudge: boolean;
  soundMute: boolean;
  centreAlert: boolean;
}

export const DEFAULT_GUARD_SETTINGS: GuardSettings = {
  // Alerts only by default: the user mutes themselves.
  mute: false,
  muteAfterMs: 1000,
  listenMode: true,
  listenAfter: 3,
  floorWarnSecs: 60,
  shareWarnPct: 60,
  soundNudge: true,
  soundMute: true,
  centreAlert: true,
};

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

  async loadSettings(): Promise<GuardSettings> {
    const store = await getAppStore();
    const saved = await store.get<Partial<GuardSettings>>(SETTINGS_KEY);
    return { ...DEFAULT_GUARD_SETTINGS, ...saved };
  },

  /** Save and apply (thresholds from the next recording, sounds now). */
  async saveSettings(settings: GuardSettings): Promise<void> {
    const store = await getAppStore();
    await store.set(SETTINGS_KEY, settings);
    await invoke('set_interrupt_guard_settings', { settings });
  },

  /** Send the saved settings to the backend (at app start). */
  async pushSettings(): Promise<GuardSettings> {
    const settings = await interruptGuardService.loadSettings();
    await invoke('set_interrupt_guard_settings', { settings });
    return settings;
  },

  listenCoach(callback: (snapshot: CoachSnapshot) => void): Promise<() => void> {
    return listen<CoachSnapshot>(COACH_EVENT, (event) => callback(event.payload));
  },

  /** Unmute right away, leaving the guard on. */
  async unmuteNow(): Promise<void> {
    await invoke('interrupt_guard_unmute_now');
  },

  listen(callback: (event: GuardEvent) => void): Promise<() => void> {
    return listen<GuardEvent>(EVENT, (event) => callback(event.payload));
  },
};
