'use client';

import { useEffect, useRef, useState } from 'react';
import { emit, listen } from '@tauri-apps/api/event';
import { LiveNotesPanel } from '@/components/LiveNotes/LiveNotesPanel';
import { CoachPanel } from '@/components/Coach/CoachPanel';
import { CallStatusStrip } from '@/components/SidePanel/CallStatusStrip';
import { TurnCoachPanel } from '@/components/TurnCoach/TurnCoachPanel';
import { useLiveNotesContext } from '@/contexts/LiveNotesContext';
import { useCoachContext } from '@/contexts/CoachContext';
import { useTurnCoachContext } from '@/contexts/TurnCoachContext';
import type { SidePanelState } from '@/hooks/useSidePanelWindow';

type SidePanelTab = 'notes' | 'coach' | 'turns';

/** Which tabs are on. */
type TabsOn = Record<SidePanelTab, boolean>;

const TAB_LABELS: Record<SidePanelTab, string> = {
  notes: 'Live notes',
  coach: 'Coach',
  turns: 'Turn-taking',
};

/** Initial tab preference, most useful first. */
const TAB_ORDER: SidePanelTab[] = ['coach', 'turns', 'notes'];

interface Props {
  /** When true, runs inside the main window (state from context). */
  inline?: boolean;
}

/**
 * The live side panel: a tab per feature that is on (Live notes, Coach,
 * Turn-taking).
 */
export function SidePanel({ inline = false }: Props) {
  if (inline) return <InlineSidePanel />;
  return <FloatingSidePanel />;
}

function InlineSidePanel() {
  const { enabledForMeeting: notesEnabled } = useLiveNotesContext();
  const { enabledForMeeting: coachEnabled } = useCoachContext();
  const { enabled: turnsEnabled, snapshot } = useTurnCoachContext();
  const on: TabsOn = { notes: notesEnabled, coach: coachEnabled, turns: turnsEnabled };
  const [tab, setTab] = useActiveTab(on);
  const tabs = <PanelTabs on={on} active={tab} onChange={setTab} />;

  if (tab === 'coach') return <CoachPanel inline tabs={tabs} />;
  if (tab === 'turns') return <TurnCoachPanel tabs={tabs} snapshot={snapshot} />;
  return <LiveNotesPanel inline tabs={tabs} />;
}

function FloatingSidePanel() {
  const [state, setState] = useState<SidePanelState>({
    notesEnabled: false,
    coachEnabled: false,
    turnsEnabled: false,
  });
  const on: TabsOn = {
    notes: state.notesEnabled,
    coach: state.coachEnabled,
    turns: state.turnsEnabled,
  };
  const [tab, setTab] = useActiveTab(on);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    (async () => {
      const u = await listen<SidePanelState>('side-panel-state', event => {
        setState(event.payload);
      });
      if (cancelled) { u(); return; }
      unlisten = u;
      // Ask the main window for the current tabs and content now that we
      // are listening (it may have emitted before this window mounted).
      void emit('side-panel-state-request').catch(() => {});
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  if (!on.notes && !on.coach && !on.turns) {
    return (
      <div className="flex h-full flex-col">
        <CallStatusStrip />
        <p className="p-3 text-xs italic text-gray-500">Waiting for the main window…</p>
      </div>
    );
  }

  const tabs = <PanelTabs on={on} active={tab} onChange={setTab} />;

  // All stay mounted: each keeps its last content from events while hidden.
  return (
    <div className="flex h-full flex-col">
      <CallStatusStrip />
      <div className="min-h-0 flex-1" hidden={tab !== 'notes'}>
        <LiveNotesPanel tabs={tabs} />
      </div>
      <div className="min-h-0 flex-1" hidden={tab !== 'coach'}>
        <CoachPanel tabs={tabs} />
      </div>
      <div className="min-h-0 flex-1" hidden={tab !== 'turns'}>
        <TurnCoachPanel tabs={tabs} />
      </div>
    </div>
  );
}

/**
 * Which tab to show. Switches to a feature when it is turned on, and away
 * from one when it is turned off.
 */
function useActiveTab(on: TabsOn): [SidePanelTab, (tab: SidePanelTab) => void] {
  const [tab, setTab] = useState<SidePanelTab>(
    () => TAB_ORDER.find(t => on[t]) ?? 'notes'
  );
  const previous = useRef(on);
  const key = `${on.notes}${on.coach}${on.turns}`;

  useEffect(() => {
    const was = previous.current;
    previous.current = on;
    const turnedOn = TAB_ORDER.find(t => on[t] && !was[t]);
    if (turnedOn) {
      setTab(turnedOn);
      return;
    }
    setTab(current => (on[current] ? current : TAB_ORDER.find(t => on[t]) ?? current));
    // `key` captures every change to `on`.
  }, [key]);

  return [tab, setTab];
}

function PanelTabs({
  on,
  active,
  onChange,
}: {
  on: TabsOn;
  active: SidePanelTab;
  onChange: (tab: SidePanelTab) => void;
}) {
  const shown = (['notes', 'coach', 'turns'] as const).filter(t => on[t]);
  return (
    <div className="flex items-center gap-1" role="tablist" aria-label="Live panels">
      {shown.map(t => (
        <TabButton key={t} active={active === t} onClick={() => onChange(t)}>
          {TAB_LABELS[t]}
        </TabButton>
      ))}
    </div>
  );
}

function TabButton({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={
        'rounded-md px-2 py-0.5 text-sm font-medium transition-colors whitespace-nowrap ' +
        (active ? 'bg-white text-gray-900 shadow-sm' : 'text-gray-600 hover:text-gray-800')
      }
    >
      {children}
    </button>
  );
}
