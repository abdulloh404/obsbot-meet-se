import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react';
import { createPortal } from 'react-dom';

type SettingSelectProps = {
  id: string;
  value: string;
  options: readonly { value: string; label: string }[];
  disabled: boolean;
  onChange: (value: string) => void;
};

const edge = 8;
const gap = 5;
const menuMaxHeight = 280;
const measuring: CSSProperties = { position: 'fixed', top: 0, left: 0, width: 'max-content', visibility: 'hidden' };

export function SettingSelect({ id, value, options, disabled, onChange }: SettingSelectProps) {
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const search = useRef({ text: '', time: 0 });
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [placement, setPlacement] = useState<CSSProperties | null>(null);
  const selected = options.findIndex(option => option.value === value);
  const unavailable = disabled || !options.length;
  const expanded = open && !unavailable;
  const listId = `${id}-options`;
  const optionId = (index: number) => `${listId}-${index}`;

  function close() {
    search.current.text = '';
    setOpen(false);
    setPlacement(null);
  }

  function show(index: number) {
    setActive(index);
    setOpen(true);
  }

  function choose(index: number) {
    const option = options[index];
    close();
    if (option && option.value !== value) onChange(option.value);
  }

  useLayoutEffect(() => {
    if (open && unavailable) close();
  }, [open, unavailable]);

  useLayoutEffect(() => {
    const anchor = trigger.current;
    const popup = menu.current;
    if (!expanded || !anchor || !popup) return;

    const bounds = anchor.getBoundingClientRect();
    const viewport = document.documentElement;
    const width = Math.min(Math.max(bounds.width, popup.offsetWidth), viewport.clientWidth - 2 * edge);
    const spaceBelow = viewport.clientHeight - bounds.bottom - gap - edge;
    const spaceAbove = bounds.top - gap - edge;
    const desiredHeight = Math.min(popup.scrollHeight + popup.offsetHeight - popup.clientHeight, menuMaxHeight);
    const above = spaceBelow < desiredHeight && spaceAbove > spaceBelow;
    setPlacement({
      position: 'fixed',
      left: Math.max(edge, Math.min(bounds.left, viewport.clientWidth - width - edge)),
      top: above ? undefined : bounds.bottom + gap,
      bottom: above ? viewport.clientHeight - bounds.top + gap : undefined,
      width,
      maxHeight: Math.max(0, Math.min(menuMaxHeight, above ? spaceAbove : spaceBelow)),
    });

    function outside(event: PointerEvent) {
      const target = event.target;
      if (target instanceof Node && !anchor?.contains(target) && !popup?.contains(target)) close();
    }

    function scroll(event: Event) {
      if (!(event.target instanceof Node && popup?.contains(event.target))) close();
    }

    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('scroll', scroll, true);
    window.addEventListener('resize', close);
    return () => {
      document.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('scroll', scroll, true);
      window.removeEventListener('resize', close);
    };
  }, [expanded]);

  useLayoutEffect(() => {
    const popup = menu.current;
    const option = popup?.children[active];
    if (!expanded || !popup || !option) return;
    const viewport = popup.getBoundingClientRect();
    const bounds = option.getBoundingClientRect();
    if (bounds.top < viewport.top) popup.scrollTop -= viewport.top - bounds.top;
    else if (bounds.bottom > viewport.bottom) popup.scrollTop += bounds.bottom - viewport.bottom;
  }, [active, expanded, placement]);

  function handleKey(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === 'Tab') {
      close();
      return;
    }
    if (event.key === 'Escape') {
      if (expanded) {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
      return;
    }
    if (unavailable || event.altKey || event.ctrlKey || event.metaKey) return;

    switch (event.key) {
      case 'ArrowDown':
      case 'ArrowUp': {
        event.preventDefault();
        const down = event.key === 'ArrowDown';
        if (!expanded) show(selected >= 0 ? selected : down ? 0 : options.length - 1);
        else setActive(Math.max(0, Math.min(options.length - 1, active + (down ? 1 : -1))));
        return;
      }
      case 'Home':
      case 'End':
        event.preventDefault();
        show(event.key === 'Home' ? 0 : options.length - 1);
        return;
      case 'Enter':
      case ' ':
        event.preventDefault();
        if (expanded) choose(active);
        else show(Math.max(0, selected));
        return;
    }

    if (event.key.length !== 1 || event.nativeEvent.isComposing) return;
    const time = Date.now();
    const letter = event.key.toLocaleLowerCase();
    const previous = time - search.current.time < 600 ? search.current.text : '';
    const repeated = previous.length > 0 && [...previous].every(character => character === letter);
    const text = repeated ? letter : previous + letter;
    search.current = { text, time };
    const from = expanded ? active : selected;
    const offset = text.length === 1 || from < 0 ? 1 : 0;
    for (let index = 0; index < options.length; index += 1) {
      const match = (from + offset + index) % options.length;
      if (options[match].label.toLocaleLowerCase().startsWith(text)) {
        event.preventDefault();
        show(match);
        return;
      }
    }
  }

  return <div className="setting-select">
    <button
      ref={trigger}
      id={id}
      type="button"
      className="setting-select-trigger"
      role="combobox"
      aria-expanded={expanded}
      aria-haspopup="listbox"
      aria-controls={expanded ? listId : undefined}
      aria-activedescendant={expanded && options[active] ? optionId(active) : undefined}
      disabled={unavailable}
      onBlur={close}
      onKeyDown={handleKey}
      onClick={() => {
        if (expanded) close();
        else {
          trigger.current?.focus({ preventScroll: true });
          show(Math.max(0, selected));
        }
      }}
    >
      <span className="setting-select-value">{options[selected]?.label ?? (value || 'Unavailable')}</span>
      <svg className="setting-select-chevron" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="m6 9 6 6 6-6" />
      </svg>
    </button>

    {expanded && createPortal(<div ref={menu} id={listId} role="listbox" aria-labelledby={id} className="setting-select-menu" style={placement ?? measuring}>
      {options.map((option, index) => <div
        key={option.value}
        id={optionId(index)}
        role="option"
        aria-selected={index === selected}
        data-active={index === active}
        className="setting-select-option"
        onPointerMove={event => { if (event.pointerType === 'mouse') setActive(index); }}
        onMouseDown={event => event.preventDefault()}
        onClick={() => choose(index)}
      >
        <span className="setting-select-option-label">{option.label}</span>
        {index === selected && <svg className="setting-select-check" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.85" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="m5 12 4 4L19 6" />
        </svg>}
      </div>)}
    </div>, document.body)}
  </div>;
}
