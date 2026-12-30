import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Window } from "./chrome";
import { errorText } from "./messages";
import { errorCode } from "./transport";
import type { ErrorCode, Light, Timer, TimerKind, TimerSpec, Transport, Weekday } from "./transport";

const REFRESH_MS = 10_000;

const KINDS: [TimerKind, string][] = [
  ["on", "Encender"],
  ["off", "Apagar"],
  ["sleep", "Dormir (apagado gradual)"],
  ["sunrise", "Amanecer (encendido gradual)"],
];

const DAYS: [Weekday, string, string][] = [
  ["mon", "Lunes", "lun"],
  ["tue", "Martes", "mar"],
  ["wed", "Miércoles", "mié"],
  ["thu", "Jueves", "jue"],
  ["fri", "Viernes", "vie"],
  ["sat", "Sábado", "sáb"],
  ["sun", "Domingo", "dom"],
];

const DURATIONS = [10, 20, 30, 45, 60, 90, 120];

function describe({ kind, time, in_minutes, duration_minutes }: TimerSpec) {
  const when = time === undefined ? `en ${in_minutes} min` : `a las ${time}`;
  if (kind === "on") return `Encender ${when}`;
  if (kind === "off") return `Apagar ${when}`;
  if (kind === "sleep") return `Dormir ${when}, durante ${duration_minutes} min`;
  return `Amanecer completo ${when}, durante ${duration_minutes} min`;
}

function status({ next, running }: Timer) {
  if (running) return "En curso";
  if (!next) return "Desactivado";
  const [date, time] = next.split("T");
  const [, month, day] = date.split("-");
  return `Próximo inicio: ${day}/${month} a las ${time}`;
}

interface Props {
  transport: Transport;
  lights: Light[];
  /** Whether the timers are on screen; hidden ones are not asked for. */
  active: boolean;
}

export function Timers({ transport, lights, active }: Props) {
  const [timers, setTimers] = useState<Timer[] | null>(null);
  const [error, setError] = useState<ErrorCode>();
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  /** Counts changes, so a list asked for before one cannot undo it. */
  const changes = useRef(0);

  const load = useCallback(async () => {
    const asked = changes.current;
    try {
      const listed = await transport.listTimers();
      if (asked === changes.current) setTimers(listed);
    } catch (error) {
      // A change that failed keeps its message; a list that failed is asked for again.
      setError((shown) => shown ?? errorCode(error));
      return;
    }
    setError(undefined);
  }, [transport]);

  useEffect(() => {
    if (!active) return;
    void load();
    const every = setInterval(() => {
      if (!document.hidden) void load();
    }, REFRESH_MS);
    return () => clearInterval(every);
  }, [load, active]);

  /** True once the server accepted it. */
  const change = async (send: () => Promise<(timers: Timer[]) => Timer[]>) => {
    if (busy) return false;
    setBusy(true);
    setError(undefined);
    try {
      const apply = await send();
      changes.current += 1;
      setTimers((current) => apply(current ?? []));
      return true;
    } catch (error) {
      setError(errorCode(error));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const toggle = ({ id, spec }: Timer) =>
    change(async () => {
      const saved = await transport.updateTimer(id, { ...spec, enabled: !spec.enabled });
      return (current) => current.map((timer) => (timer.id === id ? saved : timer));
    });

  const remove = (id: number) =>
    change(async () => {
      const left = await transport.deleteTimer(id);
      return () => left;
    });

  const create = async (spec: TimerSpec) => {
    const created = await change(async () => {
      const timer = await transport.createTimer(spec);
      return (current) => [...current, timer];
    });
    if (created) setAdding(false);
  };

  const nameOf = (id?: string) =>
    id === undefined ? "Todas" : (lights.find((light) => light.id === id)?.name ?? id);

  return (
    <Window title="Timers" wide>
      <p className="note">
        Los timers solo funcionan mientras el equipo del servidor está encendido y sin suspender.
        Una orden manual detiene el apagado gradual o el amanecer en esa luz.
      </p>
      {timers?.length === 0 && <p className="note">No hay timers.</p>}
      <ul className="timers">
        {timers?.map((timer) => {
          const title = describe(timer.spec);
          const days = DAYS.filter(([day]) => timer.spec.days.includes(day))
            .map(([, , short]) => short)
            .join(", ");
          const enabled = timer.spec.enabled;
          return (
            <li key={timer.id}>
              <span>{title}</span>
              <span className="detail">
                {nameOf(timer.spec.light)} · {days || "una vez"} · {status(timer)}
              </span>
              <div className="connect-actions">
                <button
                  type="button"
                  className="button"
                  aria-label={`${enabled ? "Desactivar" : "Activar"} ${title}`}
                  aria-disabled={busy}
                  onClick={() => void toggle(timer)}
                >
                  {enabled ? "Desactivar" : "Activar"}
                </button>
                <button
                  type="button"
                  className="button"
                  aria-label={`Eliminar ${title}`}
                  aria-disabled={busy}
                  onClick={() => void remove(timer.id)}
                >
                  Eliminar
                </button>
              </div>
            </li>
          );
        })}
      </ul>
      <p className="connect-error note-error" role={error && "alert"}>
        {error && errorText[error]}
      </p>
      {adding ? (
        <TimerForm
          lights={lights}
          busy={busy}
          onCreate={(spec) => void create(spec)}
          onCancel={() => {
            setAdding(false);
            setError(undefined);
          }}
        />
      ) : (
        <div className="rename">
          <button type="button" className="button" onClick={() => setAdding(true)}>
            Nuevo timer
          </button>
        </div>
      )}
    </Window>
  );
}

interface FormProps {
  lights: Light[];
  busy: boolean;
  onCreate: (spec: TimerSpec) => void;
  onCancel: () => void;
}

function TimerForm({ lights, busy, onCreate, onCancel }: FormProps) {
  const [kind, setKind] = useState<TimerKind>("on");
  const [light, setLight] = useState("");
  const [start, setStart] = useState<"at" | "in">("at");
  const [time, setTime] = useState("07:00");
  const [minutes, setMinutes] = useState("30");
  const [duration, setDuration] = useState("30");
  const [days, setDays] = useState<Weekday[]>([]);

  const fade = kind === "sleep" || kind === "sunrise";
  const later = kind === "sleep" && start === "in";

  const submit = (event: FormEvent) => {
    event.preventDefault();
    onCreate({
      kind,
      ...(light && { light }),
      ...(later ? { in_minutes: Number(minutes) } : { time }),
      ...(fade && { duration_minutes: Number(duration) }),
      days: later ? [] : DAYS.map(([day]) => day).filter((day) => days.includes(day)),
      enabled: true,
    });
  };

  const flip = (day: Weekday) =>
    setDays((chosen) =>
      chosen.includes(day) ? chosen.filter((other) => other !== day) : [...chosen, day],
    );

  return (
    <form className="connect" onSubmit={submit}>
      <label>
        Tipo
        <select value={kind} onChange={(event) => setKind(event.target.value as TimerKind)}>
          {KINDS.map(([value, text]) => (
            <option key={value} value={value}>
              {text}
            </option>
          ))}
        </select>
      </label>
      <label>
        Luz
        <select value={light} onChange={(event) => setLight(event.target.value)}>
          <option value="">Todas</option>
          {lights.map(({ id, name }) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
      </label>
      {kind === "sleep" && (
        <label>
          Empezar
          <select value={start} onChange={(event) => setStart(event.target.value as "at" | "in")}>
            <option value="at">A una hora</option>
            <option value="in">Dentro de unos minutos</option>
          </select>
        </label>
      )}
      {later ? (
        <label>
          Minutos desde ahora
          <input
            type="number"
            inputMode="numeric"
            min={0}
            max={720}
            required
            value={minutes}
            onChange={(event) => setMinutes(event.target.value)}
          />
        </label>
      ) : (
        <label>
          {kind === "sunrise" ? "Luz completa a las" : "Hora"}
          <input
            type="time"
            required
            value={time}
            onChange={(event) => setTime(event.target.value)}
          />
        </label>
      )}
      {fade && (
        <label>
          Duración
          <select value={duration} onChange={(event) => setDuration(event.target.value)}>
            {DURATIONS.map((value) => (
              <option key={value} value={value}>
                {value} minutos
              </option>
            ))}
          </select>
        </label>
      )}
      {kind === "sunrise" && (
        <p className="detail">
          El amanecer empieza antes, con luz cálida y tenue, y llega al máximo a esa hora.
        </p>
      )}
      {!later && (
        <>
          <div className="days" role="group" aria-label="Días">
            {DAYS.map(([day, name, short]) => (
              <button
                key={day}
                type="button"
                className="button"
                aria-label={name}
                aria-pressed={days.includes(day)}
                onClick={() => flip(day)}
              >
                {short}
              </button>
            ))}
          </div>
          <p className="detail">Sin días marcados se ejecuta una sola vez.</p>
        </>
      )}
      <div className="connect-actions">
        <button className="button primary" type="submit" aria-disabled={busy}>
          {busy ? "Guardando…" : "Crear timer"}
        </button>
        <button className="button" type="button" onClick={onCancel}>
          Cancelar
        </button>
      </div>
    </form>
  );
}
