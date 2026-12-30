import { invoke, isTauri } from "@tauri-apps/api/core";

export type Power = "on" | "off";

export interface Color {
  hue: number;
  saturation: number;
}

/** A partial change: only the fields present are changed. */
export interface LightState {
  power?: Power;
  /** 1 to 100. */
  brightness?: number;
  /** 0 (warm) to 100 (cold). */
  temperature?: number;
  color?: Color;
  mode?: "white" | "color";
}

export interface Scene {
  id: string;
  name: string;
  state: LightState;
}

/** The optional fields are absent when the light does not support them. */
export interface Light extends Omit<LightState, "power"> {
  id: string;
  name: string;
  power: Power | null;
  link: "online" | "offline" | "auth_failed";
}

export type TimerKind = "on" | "off" | "sleep" | "sunrise";

export type Weekday = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";

/** Times are the server's local time. */
export interface TimerSpec {
  kind: TimerKind;
  /** Absent means every light. */
  light?: string;
  /** "HH:MM". For a sunrise, when the light is complete. */
  time?: string;
  /** Only for sleep, instead of `time`. */
  in_minutes?: number;
  duration_minutes?: number;
  /** Empty means once. */
  days: readonly Weekday[];
  enabled: boolean;
}

export interface Timer {
  id: number;
  spec: TimerSpec;
  /** Local "YYYY-MM-DDTHH:MM" of the next start; null while disabled. */
  next: string | null;
  running: boolean;
}

const ERROR_CODES = [
  "bad_request",
  "unauthorized",
  "light_not_found",
  "light_auth_failed",
  "light_offline",
  "not_confirmed",
  "internal",
  "invalid_name",
  "unsupported",
  "timer_not_found",
  "too_many_timers",
  "not_configured",
  "invalid_address",
  "server_unreachable",
  "timeout",
  "storage",
  "invalid_qr",
  "scanner_unavailable",
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

/** Every method rejects with `{ code }`; read it with `errorCode`. */
export interface Transport {
  listLights(): Promise<Light[]>;
  setPower(id: string, power: Power): Promise<Light>;
  renameLight(id: string, name: string): Promise<Light>;
  setState(id: string, change: LightState): Promise<Light>;
  listScenes(): Promise<Scene[]>;
  /** Saves the current state of a light as the user's scene. */
  saveScene(light: string): Promise<Scene>;
  listTimers(): Promise<Timer[]>;
  createTimer(spec: TimerSpec): Promise<Timer>;
  updateTimer(id: number, spec: TimerSpec): Promise<Timer>;
  /** Resolves to the timers that are left. */
  deleteTimer(id: number): Promise<Timer[]>;
  /** Null when the connection is configured outside the interface (browser). */
  connection: {
    get(): Promise<{ address: string } | null>;
    save(address: string, token: string): Promise<void>;
    forget(): Promise<void>;
    /** Present only where the device can scan the server's QR code. False if cancelled. */
    scan?(): Promise<boolean>;
  } | null;
}

const isErrorCode = (code: unknown): code is ErrorCode =>
  (ERROR_CODES as readonly unknown[]).includes(code);

export function errorCode(error: unknown): ErrorCode {
  const code = (error as { code?: unknown } | null)?.code;
  return isErrorCode(code) ? code : "internal";
}

export const tauriTransport: Transport = {
  listLights: () => invoke("list_lights"),
  setPower: (id, power) => invoke("set_power", { id, power }),
  renameLight: (id, name) => invoke("rename_light", { id, name }),
  setState: (id, change) => invoke("set_state", { id, change }),
  listScenes: () => invoke("list_scenes"),
  saveScene: (light) => invoke("save_scene", { light }),
  listTimers: () => invoke("list_timers"),
  createTimer: (spec) => invoke("create_timer", { spec }),
  updateTimer: (id, spec) => invoke("update_timer", { id, spec }),
  deleteTimer: (id) => invoke("delete_timer", { id }),
  connection: {
    get: () => invoke("get_connection"),
    save: (address, token) => invoke("save_connection", { address, token }),
    forget: () => invoke("forget_connection"),
    ...(navigator.userAgent.includes("Android") && {
      scan: () => invoke<boolean>("scan_connection"),
    }),
  },
};

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let response: Response;
  let body: unknown;
  try {
    response = await fetch(path, { ...init, signal: AbortSignal.timeout(15_000) });
    body = await response.json();
  } catch (error) {
    const timedOut = error instanceof DOMException && error.name === "TimeoutError";
    // The dev proxy answers without JSON when the server is down.
    throw { code: timedOut ? "timeout" : "server_unreachable" };
  }
  if (!response.ok) throw { code: errorCode(body) };
  return body as T;
}

const sendJson = <T>(method: "POST" | "PUT", path: string, body: object) =>
  request<T>(path, {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });

const putJson = <T>(path: string, body: object) => sendJson<T>("PUT", path, body);

const put = (id: string, what: "power" | "name" | "state", body: object) =>
  putJson<Light>(`/api/lights/${encodeURIComponent(id)}/${what}`, body);

export const browserTransport: Transport = {
  listLights: () => request("/api/lights"),
  setPower: (id, power) => put(id, "power", { power }),
  renameLight: (id, name) => put(id, "name", { name }),
  setState: (id, change) => put(id, "state", change),
  listScenes: () => request("/api/scenes"),
  saveScene: (light) => putJson("/api/scenes/custom", { light }),
  listTimers: () => request("/api/timers"),
  createTimer: (spec) => sendJson("POST", "/api/timers", spec),
  updateTimer: (id, spec) => putJson(`/api/timers/${id}`, spec),
  deleteTimer: (id) => request(`/api/timers/${id}`, { method: "DELETE" }),
  connection: null,
};

export const defaultTransport = () => (isTauri() ? tauriTransport : browserTransport);
