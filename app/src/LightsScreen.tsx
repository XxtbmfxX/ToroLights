import { useEffect, useId, useState, type FormEvent } from "react";
import { Dialog, Disclosure, Scene, Shell, TabPanel, Tabs, Window } from "./chrome";
import { Brightness, ColorControls, hasColorControls, Scenes } from "./Controls";
import { errorText } from "./messages";
import { Music } from "./Music";
import { Timers } from "./Timers";
import { errorCode } from "./transport";
import type { ErrorCode, Light, LightState, Power, Scene as Preset, Transport } from "./transport";
import { isPowerOnly, useLights, type Command } from "./useLights";

const TABS = ["Luces", "Timers", "Música"] as const;

interface Props {
  transport: Transport;
  onNotConfigured: () => void;
  onEditConnection: (() => void) | null;
}

export function LightsScreen({ transport, onNotConfigured, onEditConnection }: Props) {
  const { lights, listError, stale: unwatched, commands, scenes, ...actions } =
    useLights(transport);
  const { setPower, adjust, saveScene, rename } = actions;
  const stale = unwatched || listError !== null;
  const tabs = useId();
  const [tab, setTab] = useState<(typeof TABS)[number]>("Luces");

  useEffect(() => {
    if (listError === "not_configured") onNotConfigured();
  }, [listError, onNotConfigured]);

  const lit = !stale && !!lights?.some((light) => statusOf(light) === "on");
  let summary = "Conectado al servidor";
  if (listError) summary = lights ? errorText[listError] : "Reintentando cada 3 segundos…";
  else if (!lights) summary = "Conectando…";

  return (
    <Shell
      lit={lit}
      taskbar={
        <>
          <p role="status" className={listError ? "summary failed" : "summary"}>
            {summary}
          </p>
          {onEditConnection && (
            <button className="button" type="button" onClick={onEditConnection}>
              Conexión
            </button>
          )}
        </>
      }
    >
      <Tabs id={tabs} tabs={TABS} selected={tab} onSelect={setTab} />
      <TabPanel id={tabs} tab="Luces" selected={tab}>
        {lights && lights.length > 1 && (
          <AllWindow
            lights={lights}
            commands={commands}
            stale={stale}
            scenes={scenes}
            onPower={(power) => lights.forEach((light) => void setPower(light.id, power))}
            onAdjust={(id, change) => void adjust(id, change)}
          />
        )}
        {lights?.map((light, index) => (
          <LightWindow
            key={light.id}
            light={light}
            command={commands[light.id]}
            stale={stale}
            mascot={index % 2 ? "bunny" : "ghost"}
            scenes={scenes}
            onPower={(power) => void setPower(light.id, power)}
            onAdjust={(change) => void adjust(light.id, change)}
            onSaveScene={() => saveScene(light.id)}
            onRename={(name) => rename(light.id, name)}
          />
        ))}
        {!lights && <Notice title="Tus luces" label="Cargando…" error={listError} />}
        {lights?.length === 0 && (
          <Notice
            title="Tus luces"
            label="Sin luces"
            message="El servidor no tiene ampolletas configuradas. Importa sus claves en el servidor."
          />
        )}
      </TabPanel>
      <TabPanel id={tabs} tab="Timers" selected={tab}>
        {lights?.length ? (
          <Timers transport={transport} lights={lights} active={tab === "Timers"} />
        ) : (
          <p className="note">Los timers aparecen cuando hay luces disponibles.</p>
        )}
      </TabPanel>
      <TabPanel id={tabs} tab="Música" selected={tab}>
        <Music />
      </TabPanel>
    </Shell>
  );
}

interface NoticeProps {
  title: string;
  label: string;
  message?: string;
  error?: ErrorCode | null;
}

function Notice({ title, label, message, error }: NoticeProps) {
  const text = error ? errorText[error] : message;
  return (
    <Window title={title}>
      <div role="status">
        <Scene mood={text ? "lost" : "asleep"} mascot="ghost">
          {text && <Dialog>{text}</Dialog>}
        </Scene>
        <p className="state">{error ? "No se pudo cargar" : label}</p>
      </div>
    </Window>
  );
}

const LABELS = {
  on: "Encendida",
  off: "Apagada",
  unknown: "Estado desconocido",
  offline: "Sin conexión",
  auth_failed: "Clave rechazada",
};

const EXPLANATIONS: Partial<Record<keyof typeof LABELS, string>> = {
  unknown: "La ampolleta aún no informó su estado. Puedes encenderla o apagarla igual.",
  offline: errorText.light_offline,
  auth_failed: errorText.light_auth_failed,
};

const statusOf = (light: Light) =>
  light.link === "online" ? (light.power ?? "unknown") : light.link;

/** What a light is doing or last did, in words. */
function labelOf(light: Light, command: Command | undefined, stale: boolean) {
  if (command && !command.error) {
    if (!isPowerOnly(command.change)) return "Ajustando…";
    return command.change.power === "on" ? "Encendiendo…" : "Apagando…";
  }
  return stale ? "Sin confirmar" : LABELS[statusOf(light)];
}

interface AllWindowProps {
  lights: Light[];
  commands: Record<string, Command>;
  stale: boolean;
  scenes: Preset[];
  onPower: (power: Power) => void;
  onAdjust: (id: string, change: LightState) => void;
}

function AllWindow({ lights, commands, stale, scenes, onPower, onAdjust }: AllWindowProps) {
  const online = lights.filter((light) => light.link === "online");
  const failed = lights.map((light) => commands[light.id]?.error).join();
  const busy = lights.some((light) => commands[light.id] && !commands[light.id].error);
  const every = (power: Power) => !stale && lights.every((light) => statusOf(light) === power);

  const half = (power: Power, text: string) => (
    <button
      type="button"
      className={`half ${power}`}
      aria-pressed={every(power)}
      aria-disabled={busy}
      onClick={() => {
        if (!busy) onPower(power);
      }}
    >
      {text}
    </button>
  );

  return (
    <Window title="Todas" wide>
      <ul className="results" aria-live="polite">
        {lights.map((light) => {
          const command = commands[light.id];
          return (
            <li key={light.id} aria-label={light.name}>
              <span>{light.name}</span>
              <span>
                {command?.error ? errorText[command.error] : labelOf(light, command, stale)}
              </span>
            </li>
          );
        })}
      </ul>
      <div className="rocker">
        {half("off", "Apagar todas")}
        {half("on", "Encender todas")}
      </div>
      <Brightness lights={online} reset={failed} onAdjust={onAdjust} />
      {(hasColorControls(online) || (online.length > 0 && scenes.length > 0)) && (
        <Disclosure label="Más ajustes de todas">
          <ColorControls lights={online} reset={failed} onAdjust={onAdjust} />
          <Scenes scenes={scenes} lights={online} onAdjust={onAdjust} />
        </Disclosure>
      )}
    </Window>
  );
}

function Rename({ name, onRename }: { name: string; onRename: (name: string) => Promise<void> }) {
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ErrorCode>();
  const [closed, setClosed] = useState(false);

  const close = () => {
    setEditing(false);
    setError(undefined);
    setClosed(true);
  };

  if (!editing) {
    return (
      <div className="rename">
        <button
          type="button"
          className="button quiet"
          aria-label={`Renombrar ${name}`}
          // Closing the form removes the focused control.
          autoFocus={closed}
          onClick={() => setEditing(true)}
        >
          Renombrar
        </button>
      </div>
    );
  }

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      await onRename(String(new FormData(event.currentTarget).get("name")));
      close();
    } catch (error) {
      setError(errorCode(error));
    }
    setBusy(false);
  };

  return (
    <form className="connect" onSubmit={(event) => void save(event)}>
      <label>
        Nombre
        <input name="name" defaultValue={name} maxLength={32} autoComplete="off" autoFocus />
      </label>
      <div className="connect-actions">
        <button className="button primary" type="submit" aria-disabled={busy}>
          {busy ? "Guardando…" : "Guardar"}
        </button>
        <button className="button" type="button" onClick={close}>
          Cancelar
        </button>
      </div>
      <p className="connect-error" role="alert">
        {error && errorText[error]}
      </p>
    </form>
  );
}

interface LightWindowProps {
  light: Light;
  command: Command | undefined;
  /** We stopped hearing from the server, so the last state may be wrong by now. */
  stale: boolean;
  mascot: "ghost" | "bunny";
  scenes: Preset[];
  onPower: (power: Power) => void;
  onAdjust: (change: LightState) => void;
  onSaveScene: () => Promise<void>;
  onRename: (name: string) => Promise<void>;
}

function LightWindow(props: LightWindowProps) {
  const { light, command, stale, mascot, scenes, onPower, onAdjust, onRename } = props;
  const online = light.link === "online" ? [light] : [];
  const status = statusOf(light);
  const busy = !!command && !command.error;
  const sending = busy && isPowerOnly(command.change) ? command.change.power : null;
  const confirmed = stale ? null : status;

  const label = labelOf(light, command, stale);

  let message: string | undefined;
  if (command?.error) message = errorText[command.error];
  else if (busy) message = undefined;
  else if (stale) message = `Último estado conocido: ${LABELS[status].toLowerCase()}.`;
  else message = EXPLANATIONS[status];

  const mood = confirmed === "on" ? "awake" : confirmed === "off" ? "asleep" : "lost";
  const unavailable = light.link !== "online" || busy;

  const half = (power: Power, text: string) => (
    <button
      type="button"
      className={`half ${power}`}
      aria-label={`${text} ${light.name}`}
      aria-pressed={confirmed === power}
      aria-disabled={unavailable}
      data-sending={sending === power || undefined}
      onClick={() => {
        if (!unavailable) onPower(power);
      }}
    >
      {text}
    </button>
  );

  return (
    <Window title={light.name} lit={mood === "awake"}>
      <div role="status">
        <span className="sr-only">{light.name}: </span>
        <Scene mood={mood} mascot={mascot}>
          {message && <Dialog>{message}</Dialog>}
        </Scene>
        <p className="state">
          <span>{label}</span>
          {busy && <span className="progress" aria-hidden="true" />}
        </p>
      </div>
      <div className="rocker">
        {half("off", "Apagar")}
        {half("on", "Encender")}
      </div>
      <Brightness lights={online} reset={command?.error} onAdjust={(_, change) => onAdjust(change)} />
      <Disclosure label={`Más ajustes de ${light.name}`}>
        <ColorControls
          lights={online}
          reset={command?.error}
          onAdjust={(_, change) => onAdjust(change)}
        />
        <Scenes
          scenes={scenes}
          lights={online}
          onAdjust={(_, change) => onAdjust(change)}
          onSave={online.length ? props.onSaveScene : undefined}
        />
        <Rename name={light.name} onRename={onRename} />
      </Disclosure>
    </Window>
  );
}
