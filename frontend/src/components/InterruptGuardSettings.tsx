'use client';

import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Switch } from '@/components/ui/switch';
import { Label } from '@/components/ui/label';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { interruptGuardService, type GuardSettings } from '@/services/interruptGuardService';

const MUTE_AFTER = [
  { value: 500, label: 'after 0.5 s' },
  { value: 1000, label: 'after 1 s' },
  { value: 1500, label: 'after 1.5 s' },
  { value: 2000, label: 'after 2 s' },
];
const LISTEN_AFTER = [2, 3, 4, 5].map((n) => ({ value: n, label: `after ${n} in 5 min` }));
const FLOOR_WARN = [
  { value: 30, label: 'after 30 s' },
  { value: 60, label: 'after 1 min' },
  { value: 90, label: 'after 1.5 min' },
  { value: 120, label: 'after 2 min' },
  { value: 0, label: 'never' },
];
const SHARE_WARN = [50, 60, 70, 80].map((n) => ({ value: n, label: `above ${n}%` }));

/** Settings ▸ Recording: the interrupt guard and turn-taking coach. */
export function InterruptGuardSettings() {
  const [settings, setSettings] = useState<GuardSettings | null>(null);

  useEffect(() => {
    interruptGuardService
      .loadSettings()
      .then(setSettings)
      .catch((e) => toast.error(`Couldn't load interrupt guard settings: ${e}`));
  }, []);

  async function update(patch: Partial<GuardSettings>) {
    if (!settings) return;
    const prev = settings;
    const next = { ...settings, ...patch };
    setSettings(next);
    try {
      await interruptGuardService.saveSettings(next);
    } catch (e) {
      setSettings(prev);
      toast.error(`Couldn't save interrupt guard settings: ${e}`);
    }
  }

  if (!settings) return <p className="text-sm text-gray-500">Loading…</p>;

  return (
    <section className="space-y-4 py-4">
      <header>
        <h3 className="text-base font-semibold">Interrupt guard & turn-taking coach</h3>
        <p className="mt-1 text-sm text-gray-600">
          During a recording, coaches you to let others finish: alerts you when you talk over
          someone, jump in or comment over them. Muting your mic automatically is optional (off by
          default) and needs headphones. Timing changes apply from the next recording.
        </p>
      </header>

      <Row id="guard-mute" label="Mute me when I talk over someone">
        <div className="flex items-center gap-3">
          <Choice
            id="guard-mute-after"
            label="Mute delay"
            value={settings.muteAfterMs}
            options={MUTE_AFTER}
            disabled={!settings.mute}
            onChange={(muteAfterMs) => update({ muteAfterMs })}
          />
          <Switch
            id="guard-mute"
            checked={settings.mute}
            onCheckedChange={(mute) => update({ mute })}
          />
        </div>
      </Row>

      <Row id="guard-listen" label="Listen mode after repeated interruptions">
        <div className="flex items-center gap-3">
          <Choice
            id="guard-listen-after"
            label="Interruptions before listen mode"
            value={settings.listenAfter}
            options={LISTEN_AFTER}
            disabled={!settings.listenMode}
            onChange={(listenAfter) => update({ listenAfter })}
          />
          <Switch
            id="guard-listen"
            checked={settings.listenMode}
            onCheckedChange={(listenMode) => update({ listenMode })}
          />
        </div>
      </Row>

      <Row id="guard-floor" label="Tell me when I've talked too long">
        <Choice
          id="guard-floor"
          label="Talking too long"
          value={settings.floorWarnSecs}
          options={FLOOR_WARN}
          onChange={(floorWarnSecs) => update({ floorWarnSecs })}
        />
      </Row>

      <Row id="guard-share" label="Tell me when I do most of the talking">
        <Choice
          id="guard-share"
          label="Talk share"
          value={settings.shareWarnPct}
          options={SHARE_WARN}
          onChange={(shareWarnPct) => update({ shareWarnPct })}
        />
      </Row>

      <Row id="guard-sound-nudge" label="Sound on nudges and listen mode">
        <Switch
          id="guard-sound-nudge"
          checked={settings.soundNudge}
          onCheckedChange={(soundNudge) => update({ soundNudge })}
        />
      </Row>

      <Row id="guard-sound-mute" label="Sound when muted and unmuted">
        <Switch
          id="guard-sound-mute"
          checked={settings.soundMute}
          onCheckedChange={(soundMute) => update({ soundMute })}
        />
      </Row>

      <Row id="guard-centre" label="Big alert in the middle of the screen">
        <Switch
          id="guard-centre"
          checked={settings.centreAlert}
          onCheckedChange={(centreAlert) => update({ centreAlert })}
        />
      </Row>
    </section>
  );
}

function Row({ id, label, children }: { id: string; label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4">
      <Label htmlFor={id} className="font-normal">
        {label}
      </Label>
      {children}
    </div>
  );
}

function Choice({
  id,
  label,
  value,
  options,
  disabled = false,
  onChange,
}: {
  id: string;
  label: string;
  value: number;
  options: { value: number; label: string }[];
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  return (
    <Select value={String(value)} onValueChange={(v) => onChange(Number(v))} disabled={disabled}>
      <SelectTrigger id={id} className="w-44" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {options.map((option) => (
          <SelectItem key={option.value} value={String(option.value)}>
            {option.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
