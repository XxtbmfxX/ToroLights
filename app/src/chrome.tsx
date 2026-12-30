import { useId, useState, type KeyboardEvent, type ReactNode } from "react";
import { Backdrop, SceneArt, Sprite, type Mascot, type Mood } from "./art";

const focusOnMount = (element: HTMLElement | null) => element?.focus({ preventScroll: true });

interface ShellProps {
  lit?: boolean;
  taskbar?: ReactNode;
  children: ReactNode;
}

export function Shell({ lit = false, taskbar, children }: ShellProps) {
  return (
    <div className="desktop" data-lit={lit}>
      <Backdrop />
      <header className="masthead">
        <h1>ToroLights</h1>
        <p lang="ja" aria-hidden="true">
          つきのひかり
        </p>
        <Sprite name="ghost" awake={lit} className="masthead-ghost" />
        <Sprite name="ghost" awake={lit} className="masthead-ghost far" />
      </header>
      {/* Changing screens removes the focused control; keep keyboard users in place. */}
      <main tabIndex={-1} ref={focusOnMount}>
        {children}
      </main>
      {taskbar && <footer className="taskbar">{taskbar}</footer>}
    </div>
  );
}

interface WindowProps {
  title: string;
  lit?: boolean;
  /** Takes a whole row of the grid. */
  wide?: boolean;
  children: ReactNode;
}

export function Window({ title, lit = false, wide = false, children }: WindowProps) {
  const id = useId();
  return (
    <section className={wide ? "window wide" : "window"} data-lit={lit} aria-labelledby={id}>
      <div className="titlebar">
        <h2 id={id}>{title}</h2>
        <svg className="glyphs" viewBox="0 0 37 9" aria-hidden="true">
          <path d="M1 7h7v2h-7zM14 0h9v9h-9zM16 3v4h5v-4z" fillRule="evenodd" />
          <path d="M28 0h2v1h1v1h1v1h1v-1h1v-1h1v-1h2v1h-1v1h-1v1h-1v1h-1v1h1v1h1v1h1v1h1v1h-2v-1h-1v-1h-1v-1h-1v1h-1v1h-1v1h-2v-1h1v-1h1v-1h1v-1h1v-1h-1v-1h-1v-1h-1v-1h-1z" />
        </svg>
      </div>
      {children}
    </section>
  );
}

interface SceneProps {
  mood: Mood;
  mascot: Mascot;
  children?: ReactNode;
}

export function Scene({ mood, mascot, children }: SceneProps) {
  return (
    <div className="scene" data-mood={mood}>
      <SceneArt mood={mood} mascot={mascot} />
      {mood !== "lost" && !children && (
        <span className="ribbon" lang="ja" aria-hidden="true">
          {mood === "awake" ? "ひかり" : "おやすみ"}
        </span>
      )}
      {children}
    </div>
  );
}

interface TabsProps<T extends string> {
  /** Names the set of panels and ties each tab to its own. */
  id: string;
  tabs: readonly T[];
  selected: T;
  onSelect: (tab: T) => void;
}

const tabId = (id: string, tab: string) => `${id}-tab-${tab}`;
const panelId = (id: string, tab: string) => `${id}-panel-${tab}`;

export function Tabs<T extends string>({ id, tabs, selected, onSelect }: TabsProps<T>) {
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const last = tabs.length - 1;
    const at = tabs.indexOf(selected);
    const to = {
      ArrowLeft: at ? at - 1 : last,
      ArrowRight: at === last ? 0 : at + 1,
      Home: 0,
      End: last,
    }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    onSelect(tabs[to]);
    event.currentTarget.querySelectorAll("button")[to].focus();
  };

  return (
    <div className="tabs" role="tablist" aria-label="Secciones" onKeyDown={move}>
      {tabs.map((tab) => (
        <button
          key={tab}
          id={tabId(id, tab)}
          type="button"
          role="tab"
          className="button"
          aria-selected={tab === selected}
          aria-controls={panelId(id, tab)}
          tabIndex={tab === selected ? 0 : -1}
          onClick={() => onSelect(tab)}
        >
          {tab}
        </button>
      ))}
    </div>
  );
}

interface TabPanelProps {
  id: string;
  tab: string;
  selected: string;
  children: ReactNode;
}

/** Stays mounted while hidden, so nothing inside is lost. */
export function TabPanel({ id, tab, selected, children }: TabPanelProps) {
  return (
    <div
      className="panel"
      id={panelId(id, tab)}
      role="tabpanel"
      aria-labelledby={tabId(id, tab)}
      hidden={tab !== selected}
    >
      {children}
    </div>
  );
}

export function Disclosure({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  return (
    <>
      <div className="more">
        <button
          type="button"
          className="button quiet"
          aria-label={label}
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
        >
          Más ajustes <span aria-hidden="true">{open ? "▲" : "▼"}</span>
        </button>
      </div>
      <div id={id} hidden={!open}>
        {children}
      </div>
    </>
  );
}

export function Dialog({ children }: { children: ReactNode }) {
  return <p className="dialog">{children}</p>;
}
