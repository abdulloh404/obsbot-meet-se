import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import appIcon from '../assets/icon/icon.svg';
import { problem, request, useCameraSettings, type CameraControl, type CameraSettings, type ControlKind, type ControlTab, type PreviewStatus } from './camera';
import './styles.css';

const tabs = [
  ['image', 'Image', 'image'],
  ['lens', 'Lens & framing', 'frame'],
  ['other', 'Other controls', 'tune'],
  ['obsbot', 'OBSBOT', 'video'],
] as const satisfies readonly (readonly [ControlTab, string, keyof typeof glyphs])[];

const glyphs = {
  image: <><rect x="3" y="4" width="18" height="16" rx="2" /><path d="m3 15 5-5 4 4 3-3 6 6" /><circle cx="16" cy="8" r="1" /></>,
  frame: <><path d="M9 3H5a2 2 0 0 0-2 2v4m12-6h4a2 2 0 0 1 2 2v4M3 15v4a2 2 0 0 0 2 2h4m12-6v4a2 2 0 0 1-2 2h-4" /><circle cx="12" cy="12" r="3" /></>,
  tune: <><path d="M4 6h7m4 0h5M4 12h3m4 0h9M4 18h11m4 0h1" /><path d="M11 4v4m-4 2v4m8 2v4" /></>,
  video: <><rect x="3" y="6" width="13" height="12" rx="2" /><path d="m16 10 5-3v10l-5-3z" /></>,
  refresh: <><path d="M20 11a8 8 0 1 0-2 6m2-6V5m0 6h-6" /></>,
  chevron: <path d="m6 9 6 6 6-6" />,
  play: <path d="m8 5 12 7-12 7z" />,
  pause: <path d="M9 5v14m6-14v14" />,
};

function Icon({ name, size = 18 }: { name: keyof typeof glyphs; size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{glyphs[name]}</svg>;
}

function deviceName(name: string) {
  const parts = name.split(':').map(part => part.trim());
  const [model, alias] = parts;
  return parts.length === 2 && model === alias ? model ?? name.trim() : name.trim();
}

function LivePreview({ path }: { path: string }) {
  const [paused, setPaused] = useState(false);
  const [shown, setShown] = useState(true);
  const [attempt, setAttempt] = useState(0);
  const [status, setStatus] = useState<Pick<PreviewStatus, 'state'> & Partial<Pick<PreviewStatus, 'error'>>>({ state: 'stopped' });
  const [picture, setPicture] = useState<{ width: number; height: number } | null>(null);
  const previewImage = useRef<HTMLImageElement>(null);
  const commands = useRef(Promise.resolve());
  const session = useRef(0);

  useEffect(() => {
    const hide = () => setShown(false);
    const show = () => setShown(true);
    window.addEventListener('camera-hidden', hide);
    window.addEventListener('camera-shown', show);
    return () => {
      window.removeEventListener('camera-hidden', hide);
      window.removeEventListener('camera-shown', show);
    };
  }, []);

  useEffect(() => {
    const image = previewImage.current;
    if (!image) return;

    let active = true;
    let timer: number | undefined;
    const revision = ++session.current;
    const run = Boolean(path && !paused && shown);
    let lastSequence: number | null = null;
    let pendingUrl: string | null = null;
    setPicture(null);
    setStatus({ state: run ? 'starting' : 'stopped' });

    function frameLoaded() {
      if (!image || !pendingUrl || image.currentSrc !== pendingUrl) return;
      pendingUrl = null;
      const { naturalWidth: width, naturalHeight: height } = image;
      setPicture(previous => previous?.width === width && previous.height === height ? previous : { width, height });
    }

    function frameFailed() {
      pendingUrl = null;
      setPicture(null);
    }

    image.addEventListener('load', frameLoaded);
    image.addEventListener('error', frameFailed);

    async function poll() {
      if (!active) return;
      try {
        const next = await request('preview-status');
        if (!active) return;
        setStatus(previous => previous.state === next.state && previous.error === next.error ? previous : { state: next.state, error: next.error });
        // Let WebKit finish the current image before requesting the latest frame.
        if (image && next.state === 'ready' && pendingUrl === null && next.sequence !== lastSequence) {
          lastSequence = next.sequence;
          pendingUrl = `obsbot://app/preview.jpg?session=${revision}&frame=${next.sequence}`;
          image.src = pendingUrl;
        }
        if (next.state === 'starting' || next.state === 'ready') {
          timer = window.setTimeout(poll, next.state === 'ready' ? 32 : 150);
        }
      } catch (error) {
        if (active) setStatus({ state: 'error', error: problem(error) });
      }
    }

    commands.current = commands.current.then(async () => {
      if (!active) return;
      try {
        if (run) {
          await request('preview-start', { path });
          void poll();
        } else {
          await request('preview-stop');
        }
      } catch (error) {
        if (active && run) setStatus({ state: 'error', error: problem(error) });
      }
    });

    return () => {
      active = false;
      window.clearTimeout(timer);
      image.removeEventListener('load', frameLoaded);
      image.removeEventListener('error', frameFailed);
      image.removeAttribute('src');
    };
  }, [path, paused, shown, attempt]);

  const live = status.state === 'ready' && picture !== null;
  const failed = status.state === 'error';
  const idle = !path || paused || !shown;
  const stopped = status.state === 'stopped';
  const stateLabel = live ? 'Live' : !path ? 'No camera' : paused || !shown ? 'Paused' : failed ? 'Unavailable' : stopped ? 'Stopped' : 'Connecting';
  const title = !path ? 'Connect a camera' : paused || !shown ? 'Preview paused' : failed ? 'Preview unavailable' : stopped ? 'Preview stopped' : 'Waiting for video';
  const note = !path ? 'Choose a video device to see its live image.' : paused || !shown || stopped ? 'Start the preview to see the camera image.' : failed ? status.error || 'Check that the camera is connected and available.' : 'The live image will appear here.';
  const canPause = !idle && !failed && !stopped;

  function toggle() {
    if (canPause) setPaused(true);
    else if (paused) setPaused(false);
    else setAttempt(value => value + 1);
  }

  return (
    <section className="preview" aria-labelledby="preview-title">
      <header className="preview-heading">
        <h2 id="preview-title">Camera preview</h2>
        <span className={`preview-status${live ? ' is-live' : ''}`} role="status"><span aria-hidden="true" />{stateLabel}</span>
      </header>
      <div className="preview-monitor">
        {!live && <div className="empty-preview">
          <div className="viewfinder" aria-hidden="true"><Icon name="video" size={28} /></div>
          <strong>{title}</strong>
          <p>{note}</p>
        </div>}
        <img
          ref={previewImage}
          className={`live-image${live ? ' is-visible' : ''}`}
          alt="Live camera preview"
        />
      </div>
      <div className="preview-toolbar">
        <span className="preview-size">{live ? `${picture.width} × ${picture.height}` : ''}</span>
        <button className="button" onClick={toggle} disabled={!path}>
          <Icon name={canPause ? 'pause' : failed ? 'refresh' : 'play'} size={16} />
          {canPause ? 'Pause preview' : failed ? 'Retry preview' : 'Start preview'}
        </button>
      </div>
    </section>
  );
}

function normalizeEntry(kind: ControlKind, text: string) {
  if (kind === 'bytes') {
    const hex = text.replace(/\s/g, '').toLowerCase();
    const bytes = hex.match(/[\da-f]{2}/g);
    if (!bytes || bytes.join('') !== hex) throw new Error('Enter hexadecimal bytes in pairs.');
    return bytes.join(' ');
  }
  if (kind === 'number' || kind === 'range') {
    try {
      if (text.trim()) return BigInt(text.trim()).toString();
    } catch {
      // Use the same validation message for blank and malformed numbers.
    }
    throw new Error('Enter a whole number.');
  }
  return text;
}

type EditorProps = {
  control: CameraControl;
  value: string | null;
  onEdit: CameraSettings['edit'];
  onError: CameraSettings['notify'];
};

function Entry({ control, inputId, value, disabled, onEdit, onError }: EditorProps & { inputId: string; disabled: boolean }) {
  const [draft, setDraft] = useState<string | null>(null);

  function commit() {
    if (draft === null && !control.command) return;
    try {
      const next = normalizeEntry(control.kind, draft ?? value ?? (control.kind === 'text' ? '' : '0'));
      if (control.command || next !== value) onEdit(control, next);
      if (!control.command) setDraft(null);
    } catch (error) {
      onError(`${control.name} · ${problem(error)}`, true);
    }
  }

  useEffect(() => { setDraft(null); }, [value]);

  return <div className="entry-with-action">
    <input
      className={`entry${control.kind === 'text' ? '' : ' entry-mono'}`}
      id={inputId}
      type="text"
      inputMode={control.kind === 'number' || control.kind === 'range' ? 'numeric' : undefined}
      spellCheck="false"
      placeholder={control.kind === 'bytes' ? '00 FF' : undefined}
      value={draft ?? value ?? ''}
      onChange={event => setDraft(event.target.value)}
      onBlur={control.command ? undefined : commit}
      onKeyDown={event => {
        if (event.key === 'Enter') control.command ? commit() : event.currentTarget.blur();
        if (event.key === 'Escape') setDraft(null);
      }}
      disabled={disabled}
    />
    {control.command && <button className="button" onClick={commit} disabled={disabled}>Run</button>}
  </div>;
}

function Control({ control, value, busy, loading, dirty, onEdit, onError }: EditorProps & { busy: boolean; loading: boolean; dirty: boolean }) {
  const [commandValue, setCommandValue] = useState<string | null>(null);
  const inputId = `setting-${control.id}`;
  const disabled = !control.writable || loading || (control.command && (busy || dirty));
  const selected = commandValue ?? value ?? (control.options[0]?.value ?? '0');
  let editor: ReactNode;

  if (control.kind === 'action') {
    editor = <button id={inputId} className="button" onClick={() => onEdit(control, '0')} disabled={disabled} aria-label={`Run ${control.name}`}>Run</button>;
  } else if (control.kind === 'range' && !control.command) {
    const min = Number(control.min);
    const max = Number(control.max);
    const progress = max > min && value !== null ? 100 * (Number(value) - min) / (max - min) : 0;
    const style: CSSProperties & { '--fill': string } = { '--fill': `${Math.max(0, Math.min(100, progress))}%` };
    editor = <div className="range-editor">
      <input type="range" id={inputId} min={control.min} max={control.max} step={control.step} value={value ?? control.min} disabled={disabled}
        style={style}
        onChange={event => onEdit(control, event.target.value)} />
      <output htmlFor={inputId}>{value ?? '—'}</output>
    </div>;
  } else if (control.kind === 'toggle' && !control.command) {
    editor = <label className="switch">
      <input id={inputId} type="checkbox" role="switch" checked={value === '1'} disabled={disabled}
        onChange={event => onEdit(control, event.target.checked ? '1' : '0')} />
      <span aria-hidden="true" />
    </label>;
  } else if (control.kind === 'select' || control.kind === 'toggle') {
    const options = control.kind === 'toggle' ? [{ value: '0', label: 'Off' }, { value: '1', label: 'On' }] : control.options;
    const optionValue = control.command ? selected : value ?? '';
    editor = <div className="entry-with-action">
      <div className="select-wrap">
        <select id={inputId} value={optionValue} disabled={disabled} onChange={event => {
          if (control.command) setCommandValue(event.target.value);
          else onEdit(control, event.target.value);
        }}>
          {!options.some(item => item.value === optionValue) && <option value={optionValue}>{optionValue || 'Unavailable'}</option>}
          {options.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
        </select>
        <Icon name="chevron" size={14} />
      </div>
      {control.command && <button className="button" onClick={() => onEdit(control, selected)} disabled={disabled}>Run</button>}
    </div>;
  } else {
    editor = <Entry control={control} inputId={inputId} value={value} disabled={disabled} onEdit={onEdit} onError={onError} />;
  }

  return <div className="control" title={control.details}>
    <div className="control-text">
      <label htmlFor={inputId}>{control.name}</label>
      {control.command ? <small>Runs immediately</small> : !control.writable && <small>{control.readable ? value === null ? 'Unavailable' : 'Locked' : 'Unavailable'}</small>}
    </div>
    <div className="control-editor">{editor}</div>
  </div>;
}

function SettingsPanel({ camera, tab, setTab }: { camera: CameraSettings; tab: ControlTab; setTab: (tab: ControlTab) => void }) {
  const { activity, snapshot } = camera;
  const controls = snapshot.controls.filter(control => control.tab === tab);
  const sections = [...new Set(controls.map(control => control.section))];
  const dirty = Boolean(activity.pending[tab]);
  const buttonsBusy = activity.waiting || activity.loading;

  function navigate(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    const destinations: Partial<Record<string, number>> = {
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      ArrowRight: (index + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    };
    const next = destinations[event.key];
    const destination = next === undefined ? undefined : tabs[next]?.[0];
    if (!destination) return;
    event.preventDefault();
    setTab(destination);
    document.getElementById(`tab-${destination}`)?.focus();
  }

  return <section className="settings" aria-label="Camera settings">
    <div className="tab-bar" role="tablist" aria-label="Control categories">
      {tabs.map(([id, title, icon], index) => <button
        key={id}
        type="button"
        className="tab"
        role="tab"
        id={`tab-${id}`}
        aria-selected={id === tab}
        aria-controls="tab-content"
        tabIndex={id === tab ? 0 : -1}
        onClick={() => setTab(id)}
        onKeyDown={event => navigate(event, index)}>
        <Icon name={icon} size={17} />
        <span>{title}</span>
        {Boolean(activity.pending[id]) && <span className="tab-pending" title="Pending changes" aria-label="Pending changes" />}
      </button>)}
    </div>

    <div key={tab} className="control-scroll" id="tab-content" role="tabpanel" aria-labelledby={`tab-${tab}`} tabIndex={0}>
      {activity.loading ? <p className="panel-empty">Reading camera settings…</p>
        : !camera.path ? <p className="panel-empty">Connect a camera, then select Refresh devices.</p>
          : !controls.length && <p className="panel-empty">{tab === 'obsbot' && snapshot.vendorError ? snapshot.vendorError : 'The selected camera has no controls in this tab.'}</p>}
      {!activity.loading && sections.map(section => <div className="control-section" key={section}>
        <h3>{section}</h3>
        <div className="control-list">
          {controls.filter(control => control.section === section).map(control => <Control
            key={`${camera.path}-${control.id}`}
            control={control}
            value={activity.entered[control.id] ?? control.value}
            busy={activity.waiting}
            loading={activity.loading || activity.locked}
            dirty={dirty}
            onEdit={camera.edit}
            onError={camera.notify}
          />)}
        </div>
      </div>)}
      {!activity.loading && tab === 'obsbot' && snapshot.vendorInfo && <div className="control-section">
        <h3>Device information</h3>
        <dl className="device-details">
          <div><dt>Model</dt><dd>{snapshot.vendorInfo.model || '—'}</dd></div>
          <div><dt>Firmware</dt><dd>{snapshot.vendorInfo.firmware || '—'}</dd></div>
          <div><dt>Serial number</dt><dd>{snapshot.vendorInfo.serial || '—'}</dd></div>
        </dl>
      </div>}
    </div>

    <footer className="settings-footer">
      <div className={`feedback${camera.message?.error ? ' feedback-error' : ''}`} role="status">
        {camera.message?.text || (activity.waiting ? 'Updating camera…' : dirty ? 'Changes are pending in this tab.' : '')}
      </div>
      <div className="actions">
        <button className="button subtle" onClick={() => camera.reset(tab)} disabled={buttonsBusy || !controls.some(control => control.reset !== null || control.resetError !== null)}>Reset defaults</button>
        <span className="action-spacer" />
        <button className="button" onClick={() => camera.cancel(tab)} disabled={!dirty || buttonsBusy}>Cancel</button>
        <button className="button primary" onClick={() => camera.apply(tab)} disabled={!dirty || buttonsBusy}>Apply</button>
      </div>
    </footer>
  </section>;
}

function App() {
  const camera = useCameraSettings();
  const [tab, setTab] = useState<ControlTab>('image');
  const pending = Object.values(camera.activity.pending).some(Boolean);
  const selectionLocked = pending || camera.activity.loading || camera.activity.waiting;

  useEffect(() => {
    const blocked = () => camera.notify('Apply or cancel the pending changes before closing.', true);
    window.addEventListener('camera-close-blocked', blocked);
    return () => window.removeEventListener('camera-close-blocked', blocked);
  }, []);

  return <div className="app">
    <header className="app-header">
      <div className="app-brand">
        <img src={appIcon} alt="" width="34" height="34" />
        <h1>OBSBOT <span>Meet SE</span></h1>
      </div>
      <div className="camera-picker">
        <div className="select-wrap">
          <select aria-label="Video device" value={camera.path} onChange={event => camera.select(event.target.value)} disabled={selectionLocked || !camera.devices.length}>
            {!camera.path && <option value="">{camera.activity.loading ? 'Finding cameras…' : 'No camera detected'}</option>}
            {camera.devices.map(device => <option key={device.path} value={device.path}>{deviceName(device.name)} · {device.path}</option>)}
          </select>
          <Icon name="chevron" size={15} />
        </div>
        <button className="button icon-button" title="Refresh devices" aria-label="Refresh devices" onClick={camera.refresh} disabled={selectionLocked}>
          <Icon name="refresh" />
        </button>
      </div>
    </header>
    <main className="workspace">
      <LivePreview path={camera.path} />
      <SettingsPanel camera={camera} tab={tab} setTab={setTab} />
    </main>
  </div>;
}

const root = document.getElementById('root');
if (!root) throw new Error('Could not find the application root.');
createRoot(root).render(<App />);
