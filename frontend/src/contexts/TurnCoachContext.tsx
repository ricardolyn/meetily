'use client';

import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { interruptGuardService } from '@/services/interruptGuardService';
import type { CoachSnapshot } from '@/lib/turnCoachText';

interface TurnCoachContextValue {
  /** The interrupt guard / turn-taking coach switch (remembered). */
  enabled: boolean;
  setEnabled: (enabled: boolean) => void;
  /** Latest coaching snapshot from the backend, during a recording. */
  snapshot: CoachSnapshot | null;
}

const TurnCoachContext = createContext<TurnCoachContextValue | null>(null);

/**
 * Holds the guard switch and the live coaching snapshot for the main
 * window. Pushes the saved switch and settings to the backend at start.
 */
export function TurnCoachProvider({ children }: { children: React.ReactNode }) {
  const [enabled, setEnabledState] = useState(true);
  const [snapshot, setSnapshot] = useState<CoachSnapshot | null>(null);

  useEffect(() => {
    interruptGuardService
      .loadEnabled()
      .then((value) => {
        setEnabledState(value);
        return interruptGuardService.setEnabled(value);
      })
      .catch((error) => console.error('[TurnCoach] Failed to load the switch:', error));
    interruptGuardService
      .pushSettings()
      .catch((error) => console.error('[TurnCoach] Failed to apply settings:', error));
  }, []);

  useEffect(() => {
    const unlistenCoach = interruptGuardService.listenCoach(setSnapshot);
    // A new recording starts from a clean slate.
    const unlistenGuard = interruptGuardService.listen((event) => {
      if (event.type === 'started') setSnapshot(null);
    });
    return () => {
      unlistenCoach.then((unlisten) => unlisten());
      unlistenGuard.then((unlisten) => unlisten());
    };
  }, []);

  const setEnabled = useCallback((next: boolean) => {
    setEnabledState(next);
    interruptGuardService
      .setEnabled(next)
      .catch((error) => toast.error(`Couldn't change the interrupt guard: ${error}`));
  }, []);

  const value = useMemo(() => ({ enabled, setEnabled, snapshot }), [enabled, setEnabled, snapshot]);
  return <TurnCoachContext.Provider value={value}>{children}</TurnCoachContext.Provider>;
}

export function useTurnCoachContext(): TurnCoachContextValue {
  const context = useContext(TurnCoachContext);
  if (!context) throw new Error('useTurnCoachContext must be used within TurnCoachProvider');
  return context;
}
