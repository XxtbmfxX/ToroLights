import { useEffect, useRef, useState, type FormEvent } from "react";
import { Shell, Window } from "./chrome";
import { errorText } from "./messages";
import { errorCode, type ErrorCode, type Transport } from "./transport";

interface Props {
  connection: NonNullable<Transport["connection"]>;
  address: string | null;
  initialError?: ErrorCode;
  onChanged: () => Promise<void>;
  onCancel: () => void;
}

export function ConnectScreen({ connection, address, initialError, onChanged, onCancel }: Props) {
  const [error, setError] = useState(initialError);
  const [busy, setBusy] = useState(false);
  const alert = useRef<HTMLParagraphElement>(null);

  // On a phone the keyboard can cover the message.
  useEffect(() => {
    if (error) alert.current?.scrollIntoView?.({ block: "nearest" });
  }, [error]);

  /** A change that resolves to false changed nothing, so the user stays here. */
  const run = async (change: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      if ((await change()) !== false) await onChanged();
    } catch (error) {
      setError(errorCode(error));
    }
    setBusy(false);
  };

  const scan = connection.scan;

  const save = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    // The token is read straight from the field so it never enters React state.
    const data = new FormData(form);
    void run(async () => {
      await connection.save(String(data.get("address")).trim(), String(data.get("token")).trim());
      form.reset();
    });
  };

  return (
    <Shell>
      <Window title="Conexión">
        <form className="connect" onSubmit={save}>
          {scan ? (
            <>
              <p>Escanea el código que muestra el servidor o escribe sus datos.</p>
              <button
                className="button primary"
                type="button"
                aria-disabled={busy}
                onClick={() => void run(scan)}
              >
                Escanear código QR
              </button>
            </>
          ) : (
            <p>Escribe los datos del servidor que maneja tus luces.</p>
          )}
          <label htmlFor="address">Dirección del servidor</label>
          <input
            id="address"
            name="address"
            inputMode="url"
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            placeholder="http://192.168.1.10:7420"
            defaultValue={address ?? ""}
            required
          />
          <label htmlFor="token">Token</label>
          <input id="token" name="token" type="password" autoComplete="off" required />
          <div className="connect-actions">
            <button className="button primary" type="submit" aria-disabled={busy}>
              {busy ? "Comprobando…" : "Guardar"}
            </button>
            {address !== null && (
              <>
                <button className="button" type="button" onClick={onCancel}>
                  Cancelar
                </button>
                <button
                  className="button quiet"
                  type="button"
                  aria-disabled={busy}
                  onClick={() => void run(connection.forget)}
                >
                  Olvidar conexión
                </button>
              </>
            )}
          </div>
          <p ref={alert} className="connect-error" role="alert">
            {error && errorText[error]}
          </p>
        </form>
      </Window>
    </Shell>
  );
}
