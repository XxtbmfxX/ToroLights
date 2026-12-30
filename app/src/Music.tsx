import { invoke, isTauri } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Window } from "./chrome";

// Capture, analysis and sending all happen in Rust. These wrappers live here because a
// "music.ts" next to "Music.tsx" is the same import on Windows.
interface MusicStatus {
  running: boolean;
  /** No audio for a while. */
  silent: boolean;
  /** The album art of what is playing gives the colour. */
  art: boolean;
  /** 0 to 1, for the preview. */
  levels: { bass: number; mid: number; treble: number };
  color: { hue: number; saturation: number; brightness: number } | null;
  /** Why it stopped by itself. */
  ended: string | null;
}

const startMusic = () => invoke<void>("start_music");
const stopMusic = () => invoke<void>("stop_music");
const musicStatus = () => invoke<MusicStatus>("music_status");
/** Null where album art does not apply. */
const notificationAccess = () => invoke<boolean | null>("notification_access");
const openNotificationAccess = () => invoke<void>("open_notification_access");

const POLL_MS = 200;

const REASONS: Record<string, string> = {
  sync_ended:
    "La sincronía terminó: hubo una orden manual o un timer, o el servidor dejó de recibir colores.",
  capture_ended:
    "El sistema detuvo la captura. En Android 15 o posterior también ocurre al bloquear el teléfono.",
  capture_denied: "Sin permiso no se puede escuchar lo que suena.",
  capture_unsupported: "La captura de audio necesita Android 10 o posterior.",
  capture_unavailable: "No se pudo capturar el audio de este equipo.",
  unsupported: "No hay ninguna luz conectada que admita color.",
  not_configured: "Falta la conexión con el servidor.",
  unauthorized: "El servidor rechazó el token.",
  server_unreachable: "No se encuentra el servidor.",
  timeout: "El servidor tardó demasiado en responder.",
};

const reason = (code: string) => REASONS[code] ?? "No se pudo continuar con la música.";

const codeOf = (error: unknown) =>
  String((error as { code?: unknown } | null)?.code ?? "internal");

const BANDS = [
  ["bass", "Graves"],
  ["mid", "Medios"],
  ["treble", "Agudos"],
] as const;

/** Content of the "Música" tab. */
export function Music() {
  const native = isTauri();
  const phone = native && navigator.userAgent.includes("Android");
  const [status, setStatus] = useState<MusicStatus | null>(null);
  const [access, setAccess] = useState<boolean | null>(null);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setStatus(await musicStatus());
    } catch (error) {
      setError(codeOf(error));
    }
  }, []);

  // Music keeps playing while another tab is shown.
  useEffect(() => {
    if (native) void refresh();
  }, [native, refresh]);

  const running = status?.running ?? false;
  useEffect(() => {
    if (!running) return;
    const every = setInterval(() => void refresh(), POLL_MS);
    return () => clearInterval(every);
  }, [running, refresh]);

  // Asked again on focus: the user grants it in the system settings.
  useEffect(() => {
    if (!phone) return;
    const check = () => void notificationAccess().then(setAccess, () => {});
    check();
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [phone]);

  const run = async (command: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      await command();
    } catch (error) {
      setError(codeOf(error));
    }
    await refresh();
    setBusy(false);
  };

  const shown = error ?? status?.ended ?? undefined;
  const color = running ? status?.color : null;

  return (
    <Window title="Música" wide>
      <div className="music">
      <p className="note">
        Función experimental: las luces siguen el audio con un retraso perceptible. El audio no se
        guarda ni sale de este equipo; al servidor solo llegan colores.
      </p>
      <p className="note">
        Aviso de fotosensibilidad: las luces cambian de color de forma continua. Los cambios están
        suavizados, pero si tú u otra persona presente es sensible a la luz, no la uses.
      </p>
      <div className="connect-actions">
        <button
          type="button"
          className="button"
          disabled={!native || phone}
          aria-pressed={running && !phone}
          onClick={() => void run(startMusic)}
        >
          Audio del PC
        </button>
        <button
          type="button"
          className="button"
          disabled={!phone}
          aria-pressed={running && phone}
          onClick={() => void run(startMusic)}
        >
          Audio del teléfono
        </button>
        {running && (
          <button type="button" className="button primary" onClick={() => void run(stopMusic)}>
            Detener
          </button>
        )}
      </div>
      <p className="detail">
        {!native
          ? "En el navegador no se puede capturar audio: usa la app de Windows o la de Android."
          : phone
            ? "Audio del PC solo está disponible en la app de Windows."
            : "Audio del teléfono solo está disponible en la app de Android."}
      </p>
      {phone && access === false && (
        <>
          <p className="detail">
            Con acceso a notificaciones los colores salen de la carátula, también en apps como
            Spotify. Si Android no deja activarlo, permite los ajustes restringidos en la
            información de la app.
          </p>
          <div className="connect-actions">
            <button
              type="button"
              className="button"
              onClick={() => void run(openNotificationAccess)}
            >
              Abrir acceso a notificaciones
            </button>
          </div>
        </>
      )}
      {color && status && (
        <>
          <div
            aria-hidden="true"
            style={{
              height: "3rem",
              background: `hsl(${color.hue} ${color.saturation}% 50%)`,
              opacity: color.brightness / 100,
            }}
          />
          <p className="detail">Brillo {color.brightness} %</p>
          {BANDS.map(([band, name]) => (
            <label key={band} className="detail">
              {name} <meter min={0} max={1} value={status.levels[band]} aria-label={name} />
            </label>
          ))}
          {status.silent && (
            <p className="note" role="status">
              {status.art
                ? "No llega audio de lo que suena (algunas apps, como Spotify, no permiten capturarlo): las luces siguen los colores de la carátula."
                : "No se está recibiendo audio. Revisa que haya algo sonando; algunas apps, como Spotify, no permiten capturarlo."}
            </p>
          )}
        </>
      )}
      <p className="connect-error note-error" role={shown && "alert"}>
        {shown && reason(shown)}
      </p>
      </div>
    </Window>
  );
}
