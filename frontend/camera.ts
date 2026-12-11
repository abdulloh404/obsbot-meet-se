import { useEffect, useRef, useState } from 'react';

export type ControlTab = 'image' | 'lens' | 'other' | 'obsbot';
export type ControlKind = 'range' | 'number' | 'toggle' | 'select' | 'text' | 'bytes' | 'action';

export interface Device {
  path: string;
  name: string;
}

export interface CameraControl {
  id: string;
  name: string;
  tab: ControlTab;
  section: string;
  kind: ControlKind;
  value: string | null;
  options: { value: string; label: string }[];
  min: string;
  max: string;
  step: string;
  writable: boolean;
  readable: boolean;
  inactive: boolean;
  command: boolean;
  details: string;
  reset: string | null;
  resetError: string | null;
}

export interface PreviewStatus {
  state: 'stopped' | 'starting' | 'ready' | 'error';
  sequence: number;
  error: string | null;
  width: number | null;
  height: number | null;
}

interface CameraSnapshot {
  controls: CameraControl[];
  vendorInfo: { model: string; serial: string; firmware: string } | null;
  vendorError: string | null;
}

interface CameraCommands {
  devices: { reply: Device[] };
  read: { payload: { path: string }; reply: CameraSnapshot };
  write: {
    payload: { path: string; id: string; value: string };
    reply: CameraSnapshot & { previousValue: string | null };
  };
  pending: { payload: { pending: boolean }; reply: null };
  'preview-start': { payload: { path: string }; reply: null };
  'preview-stop': { reply: null };
  'preview-status': { reply: PreviewStatus };
}

type Command = keyof CameraCommands;
type CommandArguments<T extends Command> =
  CameraCommands[T] extends { payload: infer Payload } ? [payload: Payload] : [];
type CameraRequest = <T extends Command>(
  command: T,
  ...args: CommandArguments<T>
) => Promise<CameraCommands[T]['reply']>;

declare global {
  interface Window {
    camera?: { request: CameraRequest };
  }
}

interface Activity {
  loading: boolean;
  locked: boolean;
  waiting: boolean;
  pending: Partial<Record<ControlTab, number>>;
  entered: Partial<Record<string, string>>;
}

interface UndoStep {
  id: string;
  value: string;
}

interface EditJob {
  control: CameraControl;
  value: string;
}

export type CameraSettings = ReturnType<typeof useCameraSettings>;

const emptySnapshot: CameraSnapshot = { controls: [], vendorInfo: null, vendorError: null };
const adjustmentModes = [
  { id: 0x0098090c, manual: '0', dependents: [0x0098090e, 0x0098090f, 0x0098091a] },
  { id: 0x009a0901, manual: '1', dependents: [0x009a0902] },
  { id: 0x009a090c, manual: '0', dependents: [0x009a090a] },
];

export const request: CameraRequest = (command, ...args) => {
  if (!window.camera?.request) {
    return Promise.reject(new Error('Open the desktop app to connect to the camera.'));
  }
  return window.camera.request(command, ...args);
};

export function problem(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function useCameraSettings() {
  const [devices, setDevices] = useState<Device[]>([]);
  const [path, setPath] = useState('');
  const [snapshot, setSnapshot] = useState(emptySnapshot);
  const [activity, setActivity] = useState<Activity>({ loading: true, locked: false, waiting: false, pending: {}, entered: {} });
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);
  const activePath = useRef('');
  const current = useRef(emptySnapshot);
  const undo = useRef<Partial<Record<ControlTab, UndoStep[]>>>({});
  const jobs = useRef<EditJob[]>([]);
  const writing = useRef<EditJob | null>(null);
  const working = useRef(false);
  const locked = useRef(false);
  const loading = useRef(true);
  const hostPending = useRef(false);

  function syncActivity() {
    const pending = Object.fromEntries(Object.entries(undo.current).map(([tab, steps]) => [tab, steps.length]));
    const writes = [...(writing.current ? [writing.current] : []), ...jobs.current];
    const entered = Object.fromEntries(writes.filter(job => !job.control.command).map(job => [job.control.id, job.value]));
    const waiting = working.current || (locked.current && !loading.current);
    const pendingForHost = waiting || Object.values(pending).some(Boolean);
    if (hostPending.current !== pendingForHost) {
      hostPending.current = pendingForHost;
      request('pending', { pending: pendingForHost }).catch(() => {});
    }
    setActivity({ loading: loading.current, locked: locked.current, waiting, pending, entered });
  }

  function update(value: CameraSnapshot) {
    current.current = value;
    setSnapshot(value);
  }

  function currentControl(id: string) {
    return current.current.controls.find(control => control.id === id);
  }

  function notify(text: string | null, error = false) {
    setMessage(text ? { text, error } : null);
  }

  function undoSteps(tab: ControlTab) {
    return undo.current[tab] ?? (undo.current[tab] = []);
  }

  function remember(control: CameraControl, value: string) {
    const steps = undoSteps(control.tab);
    if (steps.at(-1)?.id !== control.id) {
      steps.push({ id: control.id, value });
    }
  }

  async function loadDevice(next: string) {
    activePath.current = next;
    setPath(next);
    update(emptySnapshot);
    if (next) update(await request('read', { path: next }));
  }

  async function runExclusive(operation: () => Promise<void>, isLoading = false) {
    if (locked.current || working.current) return;
    locked.current = true;
    loading.current = isLoading;
    notify(null);
    syncActivity();
    try {
      await operation();
    } catch (error) {
      notify(problem(error), true);
    } finally {
      locked.current = false;
      loading.current = false;
      syncActivity();
    }
  }

  function hasPending() {
    return Object.values(undo.current).some(steps => steps.length);
  }

  function refresh() {
    if (hasPending()) return notify('Apply or cancel your changes before refreshing.', true);
    return runExclusive(async () => {
      const found = await request('devices');
      setDevices(found);
      const next = found.some(device => device.path === activePath.current)
        ? activePath.current
        : found[0]?.path ?? '';
      await loadDevice(next);
    }, true);
  }

  function select(next: string) {
    if (hasPending()) return notify('Apply or cancel your changes before switching cameras.', true);
    return runExclusive(() => loadDevice(next), true);
  }

  useEffect(() => { refresh(); }, []);

  async function write(control: CameraControl, value: string, retainUndo = true) {
    const before = currentControl(control.id);
    if (!before?.writable || (!before.command && before.value === null)) {
      throw new Error(`${control.name} is unavailable in the current camera mode.`);
    }
    if (!before.command && before.value === value) return;

    let previous = before.value;
    try {
      const next = await request('write', { path: activePath.current, id: control.id, value });
      previous = next.previousValue ?? previous;
      update(next);
    } catch (error) {
      // A failed request can follow a successful hardware write. Read back before discarding its undo value.
      let confirmed = false;
      try {
        update(await request('read', { path: activePath.current }));
        confirmed = currentControl(control.id)?.value === before.value;
      } catch {
        // Retain the undo value when the camera is temporarily unreachable.
      }
      if (retainUndo && !before.command && before.value !== null && !confirmed) remember(before, before.value);
      throw error;
    }

    if (before.command) return;
    const actual = currentControl(control.id)?.value;
    if (retainUndo && previous !== null && actual !== previous) remember(before, previous);
    if (actual !== value) {
      throw new Error(actual == null ? 'Could not confirm the new value.' : `The camera reported ${actual}.`);
    }
  }

  async function flushEdits() {
    if (working.current) return;
    working.current = true;
    while (jobs.current.length) {
      const job = jobs.current.shift();
      if (!job) break;
      writing.current = job;
      syncActivity();
      try {
        await write(job.control, job.value);
        if (job.control.command) notify(`${job.control.name} accepted.`);
      } catch (error) {
        notify(`${job.control.name} · ${problem(error)}`, true);
      }
    }
    working.current = false;
    writing.current = null;
    syncActivity();
  }

  function edit(control: CameraControl, value: string) {
    if (locked.current || !activePath.current) return;
    if (control.command && (working.current || undoSteps(control.tab).length)) {
      return notify('Apply or cancel your changes before running a camera command.', true);
    }
    notify(null);
    const queued = jobs.current.at(-1);
    if (queued?.control.id === control.id && !control.command) {
      queued.value = value;
    } else {
      jobs.current.push({ control, value });
    }
    syncActivity();
    void flushEdits();
  }

  function apply(tab: ControlTab) {
    if (locked.current || working.current) return;
    undo.current[tab] = [];
    syncActivity();
    notify('Camera settings applied.');
  }

  function cancel(tab: ControlTab) {
    return runExclusive(async () => {
      const steps = undoSteps(tab);
      update(await request('read', { path: activePath.current }));
      while (steps.length) {
        const { id, value } = steps[steps.length - 1];
        const control = currentControl(id);
        if (control?.value !== value) {
          if (!control) throw new Error('Reconnect the camera to restore the pending change.');
          try {
            await write(control, value, false);
          } catch (error) {
            throw new Error(`Could not restore ${control.name} · ${problem(error)}`);
          }
        }
        steps.pop();
      }
      notify('Changes canceled.');
    });
  }

  function reset(tab: ControlTab) {
    return runExclusive(async () => {
      update(await request('read', { path: activePath.current }));
      const controls = current.current.controls.filter(control => control.tab === tab && !control.command);
      const defaults = controls.filter(control => control.reset !== null);
      const modeIds = new Set(adjustmentModes.map(mode => String(mode.id)));
      const skipped = new Map<string, string>();

      function skip(control: CameraControl, reason: string) {
        skipped.set(control.id, `${control.name} (${reason})`);
      }

      for (const control of controls) {
        if (control.resetError) skip(control, control.resetError);
      }

      async function previewDefault(control: CameraControl, value: string) {
        const latest = currentControl(control.id);
        if (latest?.value === value) return;
        if (latest && !latest.writable) return skip(control, latest.details);
        try {
          await write(control, value);
        } catch (error) {
          skip(control, problem(error));
        }
      }

      for (const mode of adjustmentModes) {
        const control = defaults.find(item => item.id === String(mode.id));
        const needsManual = mode.dependents.some(id => {
          const latest = currentControl(String(id));
          return latest?.tab === tab && latest.inactive && latest.reset !== null && latest.value !== latest.reset;
        });
        if (control && needsManual) await previewDefault(control, mode.manual);
      }

      const ordered = [...defaults.filter(control => !modeIds.has(control.id)), ...defaults.filter(control => modeIds.has(control.id))];
      for (const control of ordered) {
        if (control.reset !== null) await previewDefault(control, control.reset);
      }

      const automatic = defaults.filter(control => {
        const latest = currentControl(control.id);
        return !skipped.has(control.id) && latest?.inactive && latest.value !== control.reset;
      }).map(control => control.name);
      const message = skipped.size
        ? `Skipped ${[...skipped.values()].join(' · ')}.`
        : undoSteps(tab).length ? 'Defaults previewed. Apply to keep them.' : 'Settings already match the defaults.';
      notify(automatic.length ? `${message} Auto mode controls ${automatic.join(', ')}.` : message, skipped.size > 0);
    });
  }

  return { devices, path, snapshot, activity, message, notify, refresh, select, edit, apply, cancel, reset };
}
