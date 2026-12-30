import { useEffect, useReducer, useRef } from "react";
import { errorCode } from "./transport";
import type { ErrorCode, Light, LightState, Power, Scene, Transport } from "./transport";

const POLL_MS = 3000;

export const isPowerOnly = (change: LightState) => Object.keys(change).join() === "power";

/** The last command for a light: in flight, or failed when it has an error. */
export interface Command {
  change: LightState;
  error?: ErrorCode;
}

interface State {
  /** Null until the first answer. Only holds states the server reported. */
  lights: Light[] | null;
  listError: ErrorCode | null;
  /** Nobody was watching: the states may have changed since. */
  stale: boolean;
  commands: Record<string, Command>;
  /** Logical time at which the last command for each light finished. */
  settledAt: Record<string, number>;
  scenes: Scene[];
}

type Action =
  | { type: "listed"; lights: Light[]; startedAt: number }
  | { type: "listFailed"; error: ErrorCode }
  | { type: "hidden" }
  | { type: "renamed"; id: string; name: string; at: number }
  | { type: "sent"; id: string; change: LightState }
  | { type: "scenes"; scenes: Scene[] }
  | { type: "saved"; scene: Scene }
  | { type: "confirmed"; id: string; light: Light; at: number }
  | { type: "failed"; id: string; change: LightState; error: ErrorCode; at: number };

/** The name aside, which says nothing about whether a command still matters. */
const stateOf = ({ name: _, ...state }: Light) => JSON.stringify(state);

/** The latest value of each field wins; a colour and white light replace each other. */
function merge(older: LightState, newer: LightState): LightState {
  const merged = { ...older };
  if (newer.color || newer.mode === "color") delete merged.temperature;
  if (newer.temperature !== undefined || newer.mode === "white") delete merged.color;
  if (newer.color || newer.temperature !== undefined) delete merged.mode;
  return { ...merged, ...newer };
}

function reduce(state: State, action: Action): State {
  switch (action.type) {
    case "listed": {
      const commands = { ...state.commands };
      const lights = action.lights.map((fresh) => {
        const current = state.lights?.find((light) => light.id === fresh.id);
        const command = commands[fresh.id];
        const pending = command && !command.error;
        const outdated = (state.settledAt[fresh.id] ?? 0) > action.startedAt;
        if (current && (pending || outdated)) return current;
        // A failure message no longer applies once the light reports something else.
        if (!current || stateOf(current) !== stateOf(fresh)) {
          delete commands[fresh.id];
        }
        return fresh;
      });
      return { ...state, lights, commands, listError: null, stale: false };
    }
    case "listFailed":
      return { ...state, listError: action.error };
    case "hidden":
      return { ...state, stale: true };
    case "renamed": {
      const { id, name, at } = action;
      const lights = state.lights!.map((light) => (light.id === id ? { ...light, name } : light));
      return { ...state, lights, settledAt: { ...state.settledAt, [id]: at } };
    }
    case "sent":
      return { ...state, commands: { ...state.commands, [action.id]: { change: action.change } } };
    case "scenes":
      return { ...state, scenes: action.scenes };
    case "saved": {
      const others = state.scenes.filter((scene) => scene.id !== action.scene.id);
      return { ...state, scenes: [...others, action.scene] };
    }
    case "confirmed": {
      const { [action.id]: _, ...commands } = state.commands;
      const lights = state.lights!.map((light) => (light.id === action.id ? action.light : light));
      const settledAt = { ...state.settledAt, [action.id]: action.at };
      return { ...state, lights, commands, settledAt };
    }
    case "failed": {
      const { id, change, error, at } = action;
      return {
        ...state,
        commands: { ...state.commands, [id]: { change, error } },
        settledAt: { ...state.settledAt, [id]: at },
      };
    }
  }
}

export function useLights(transport: Transport) {
  const [state, dispatch] = useReducer(reduce, {
    lights: null,
    listError: null,
    stale: false,
    commands: {},
    settledAt: {},
    scenes: [],
  });
  const clock = useRef(0);
  /** Lights with a command in flight, each with the change waiting for it to finish. */
  const sending = useRef(new Map<string, LightState | null>());
  const refresh = useRef(() => {});

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let running = false;
    let again = false;
    let stopped = false;
    let haveScenes = false;

    const poll = async () => {
      clearTimeout(timer);
      if (stopped || document.hidden) return;
      if (running) {
        again = true;
        return;
      }
      running = true;
      again = false;
      const startedAt = ++clock.current;
      let action: Action;
      try {
        action = { type: "listed", lights: await transport.listLights(), startedAt };
      } catch (error) {
        action = { type: "listFailed", error: errorCode(error) };
      }
      running = false;
      if (stopped) return;
      dispatch(action);
      // Once per connection; a failure is retried with the next poll.
      if (!haveScenes && action.type === "listed") {
        haveScenes = true;
        transport.listScenes().then(
          (scenes) => !stopped && dispatch({ type: "scenes", scenes }),
          () => (haveScenes = false),
        );
      }
      if (document.hidden) dispatch({ type: "hidden" });
      if (again) void poll();
      else if (!document.hidden) timer = setTimeout(poll, POLL_MS);
    };

    const onVisibility = () => {
      if (!document.hidden) return void poll();
      clearTimeout(timer);
      dispatch({ type: "hidden" });
    };

    refresh.current = poll;
    document.addEventListener("visibilitychange", onVisibility);
    void poll();
    return () => {
      stopped = true;
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [transport]);

  /** Sends one command at a time per light, then whatever was asked meanwhile. */
  const send = async (id: string, first: LightState) => {
    let change: LightState | null = first;
    while (change) {
      sending.current.set(id, null);
      dispatch({ type: "sent", id, change });
      try {
        const light = isPowerOnly(change)
          ? await transport.setPower(id, change.power!)
          : await transport.setState(id, change);
        dispatch({ type: "confirmed", id, light, at: ++clock.current });
      } catch (error) {
        const code = errorCode(error);
        dispatch({ type: "failed", id, change, error: code, at: ++clock.current });
      }
      change = sending.current.get(id) ?? null;
    }
    sending.current.delete(id);
    refresh.current();
  };

  const setPower = async (id: string, power: Power) => {
    if (!sending.current.has(id)) await send(id, { power });
  };

  /** While the light is busy only the latest wish is kept, so it is never flooded. */
  const adjust = async (id: string, change: LightState) => {
    if (!sending.current.has(id)) return send(id, change);
    sending.current.set(id, merge(sending.current.get(id) ?? {}, change));
  };

  /** Rejects with `{ code }`. */
  const saveScene = async (id: string) => {
    dispatch({ type: "saved", scene: await transport.saveScene(id) });
  };

  /** Rejects with `{ code }`, leaving the old name. */
  const rename = async (id: string, name: string) => {
    const light = await transport.renameLight(id, name);
    dispatch({ type: "renamed", id, name: light.name, at: ++clock.current });
    refresh.current();
  };

  return { ...state, setPower, adjust, saveScene, rename };
}
