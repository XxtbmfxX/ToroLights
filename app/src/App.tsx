import { useCallback, useEffect, useState } from "react";
import { ConnectScreen } from "./ConnectScreen";
import { LightsScreen } from "./LightsScreen";
import { errorCode, type ErrorCode, type Transport } from "./transport";

type View =
  | { screen: "opening" }
  | { screen: "lights" }
  | { screen: "connect"; error?: ErrorCode };

export default function App({ transport }: { transport: Transport }) {
  const { connection } = transport;
  const [address, setAddress] = useState<string | null>(null);
  const [view, setView] = useState<View>({ screen: connection ? "opening" : "lights" });

  const readConnection = useCallback(async () => {
    if (!connection) return;
    try {
      const saved = await connection.get();
      setAddress(saved?.address ?? null);
      setView({ screen: saved ? "lights" : "connect" });
    } catch (error) {
      setView({ screen: "connect", error: errorCode(error) });
    }
  }, [connection]);

  useEffect(() => void readConnection(), [readConnection]);

  if (view.screen === "opening") return null;
  if (view.screen === "connect" && connection) {
    return (
      <ConnectScreen
        key={address}
        connection={connection}
        address={address}
        initialError={view.error}
        onChanged={readConnection}
        onCancel={() => setView({ screen: "lights" })}
      />
    );
  }
  return (
    <LightsScreen
      transport={transport}
      onNotConfigured={readConnection}
      onEditConnection={connection && (() => setView({ screen: "connect" }))}
    />
  );
}
