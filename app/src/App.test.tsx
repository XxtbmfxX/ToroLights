import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import type { ErrorCode, Light, LightState, Scene, Timer, Transport } from "./transport";

// The Music tab has its own tests; here only that the shell keeps it alive.
vi.mock("./Music", () => ({ Music: () => <input aria-label="Música de prueba" /> }));

const desk: Light = { id: "desk", name: "Escritorio", power: "off", link: "online" };
const bed: Light = { id: "bed", name: "Velador", power: "on", link: "online" };

const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const settle = () => later(0);

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: { code: ErrorCode }) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function fakeTransport(lights: Light[] = [desk]) {
  return {
    listLights: vi.fn(async () => lights),
    setPower: vi.fn<Transport["setPower"]>(async (id, power) => ({
      ...lights.find((light) => light.id === id)!,
      power,
    })),
    renameLight: vi.fn<Transport["renameLight"]>(async (id, name) => ({
      ...lights.find((light) => light.id === id)!,
      name,
    })),
    setState: vi.fn<Transport["setState"]>(async (id, { power, ...change }) => {
      const current = lights.find((light) => light.id === id)!;
      return { ...current, ...change, power: power ?? current.power };
    }),
    listScenes: vi.fn(async (): Promise<Scene[]> => []),
    saveScene: vi.fn<Transport["saveScene"]>(async () => ({
      id: "custom",
      name: "Mi escena",
      state: { brightness: 40 },
    })),
    listTimers: vi.fn(async (): Promise<Timer[]> => []),
    createTimer: vi.fn<Transport["createTimer"]>(async (spec) => ({
      id: 1,
      spec,
      next: "2026-03-02T23:00",
      running: false,
    })),
    updateTimer: vi.fn<Transport["updateTimer"]>(async (id, spec) => ({
      id,
      spec,
      next: null,
      running: false,
    })),
    deleteTimer: vi.fn(async (_id: number): Promise<Timer[]> => []),
    connection: null as Transport["connection"],
  };
}

function fakeConnection(address: string | null) {
  let current = address === null ? null : { address };
  return {
    get: vi.fn(async () => current),
    save: vi.fn(async (address: string, _token: string) => void (current = { address })),
    forget: vi.fn(async () => void (current = null)),
  };
}

async function open(transport: Transport) {
  render(<App transport={transport} />);
  await settle();
}

const light = (name = "Escritorio") => within(screen.getByRole("region", { name }));
const button = (name: string) => screen.getByRole("button", { name });

const tab = (name: string) => screen.getByRole("tab", { name });
const show = async (name: string) => {
  fireEvent.click(tab(name));
  await settle();
};
const expand = (region: string) =>
  fireEvent.click(light(region).getByRole("button", { name: /Más ajustes/ }));

function setHidden(hidden: boolean) {
  vi.spyOn(document, "hidden", "get").mockReturnValue(hidden);
  fireEvent(document, new Event("visibilitychange"));
}

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test("shows each light with its confirmed state", async () => {
  await open(fakeTransport([desk, bed]));
  expect(light().getByText("Apagada")).toBeVisible();
  expect(button("Apagar Escritorio")).toHaveAttribute("aria-pressed", "true");
  expect(light("Velador").getByText("Encendida")).toBeVisible();
  expect(button("Encender Velador")).toHaveAttribute("aria-pressed", "true");
});

test("shows loading until the first answer", async () => {
  const transport = fakeTransport();
  const first = deferred<Light[]>();
  transport.listLights.mockReturnValueOnce(first.promise);
  await open(transport);
  expect(screen.getByText("Cargando…")).toBeVisible();
  first.resolve([desk]);
  await settle();
  expect(screen.queryByText("Cargando…")).not.toBeInTheDocument();
});

test("explains an empty list", async () => {
  await open(fakeTransport([]));
  expect(screen.getByText(/no tiene ampolletas configuradas/)).toBeVisible();
});

test("sends absolute power and claims success only once confirmed", async () => {
  const transport = fakeTransport();
  const answer = deferred<Light>();
  transport.setPower.mockReturnValueOnce(answer.promise);
  await open(transport);

  fireEvent.click(button("Encender Escritorio"));
  fireEvent.click(button("Encender Escritorio"));
  fireEvent.click(button("Apagar Escritorio"));
  await settle();
  expect(transport.setPower.mock.calls).toEqual([["desk", "on"]]);
  expect(light().getByText("Encendiendo…")).toBeVisible();
  expect(light().queryByText("Encendida")).not.toBeInTheDocument();
  expect(button("Encender Escritorio")).toHaveAttribute("aria-pressed", "false");

  transport.listLights.mockResolvedValue([{ ...desk, power: "on" }]);
  answer.resolve({ ...desk, power: "on" });
  await settle();
  expect(light().getByText("Encendida")).toBeVisible();
  expect(button("Encender Escritorio")).toHaveAttribute("aria-pressed", "true");
});

const MESSAGES: Record<ErrorCode, RegExp> = {
  bad_request: /misma versión/,
  unauthorized: /rechazó el token/,
  light_not_found: /ya no tiene esta ampolleta/,
  light_auth_failed: /clave local/,
  light_offline: /interruptor de la pared/,
  not_confirmed: /no confirmó el cambio/,
  internal: /error interno/,
  not_configured: /dirección y el token/,
  timer_not_found: /timer ya no existe/,
  too_many_timers: /demasiados timers/,
  invalid_address: /http:\/\/192\.168\.1\.10:7420/,
  server_unreachable: /misma red wifi/,
  timeout: /tardó demasiado/,
  storage: /en este dispositivo/,
  invalid_qr: /torolights-server pair/,
  scanner_unavailable: /abrir el escáner/,
  invalid_name: /1 a 32 caracteres/,
  unsupported: /no admite ese ajuste/,
};

test.each(Object.entries(MESSAGES) as [ErrorCode, RegExp][])(
  "a command failing with %s restores the confirmed state and explains",
  async (code, message) => {
    const transport = fakeTransport();
    transport.setPower.mockRejectedValueOnce({ code });
    await open(transport);
    fireEvent.click(button("Encender Escritorio"));
    await settle();
    const status = light().getByRole("status");
    expect(status).toHaveTextContent(message);
    expect(status).toHaveTextContent("Apagada");
    expect(button("Apagar Escritorio")).toHaveAttribute("aria-pressed", "true");
  },
);

test("a command error leaves once the server reports a different state", async () => {
  const transport = fakeTransport();
  transport.setPower.mockRejectedValueOnce({ code: "not_confirmed" });
  await open(transport);
  fireEvent.click(button("Encender Escritorio"));
  await settle();
  transport.listLights.mockResolvedValue([{ ...desk, power: "on" }]);
  await later(3000);
  expect(light().getByText("Encendida")).toBeVisible();
  expect(light().queryByText(MESSAGES.not_confirmed)).not.toBeInTheDocument();
});

test("a poll that started before a command does not override its result", async () => {
  const transport = fakeTransport();
  await open(transport);
  const slow = deferred<Light[]>();
  transport.listLights.mockReturnValueOnce(slow.promise);
  transport.listLights.mockReturnValue(new Promise(() => {}));
  await later(3000);

  fireEvent.click(button("Encender Escritorio"));
  await settle();
  slow.resolve([desk]);
  await settle();
  expect(light().getByText("Encendida")).toBeVisible();
});

test("a poll during a command neither ends nor contradicts it", async () => {
  const transport = fakeTransport();
  transport.setPower.mockReturnValue(new Promise(() => {}));
  await open(transport);
  fireEvent.click(button("Encender Escritorio"));
  await later(3000);
  expect(transport.listLights).toHaveBeenCalledTimes(2);
  expect(light().getByText("Encendiendo…")).toBeVisible();
});

test.each([
  ["offline", { ...desk, power: "on", link: "offline" }, "Sin conexión", /interruptor de la pared/],
  ["auth_failed", { ...desk, link: "auth_failed" }, "Clave rechazada", /clave local/],
] as [string, Light, string, RegExp][])(
  "%s is explained and cannot be commanded",
  async (_, value, label, message) => {
    const transport = fakeTransport([value]);
    await open(transport);
    expect(light().getByText(label)).toBeVisible();
    expect(light().getByText(message)).toBeVisible();
    for (const name of ["Encender Escritorio", "Apagar Escritorio"]) {
      expect(button(name)).toHaveAttribute("aria-disabled", "true");
      expect(button(name)).toHaveAttribute("aria-pressed", "false");
      fireEvent.click(button(name));
    }
    expect(transport.setPower).not.toHaveBeenCalled();
  },
);

test("an unknown state claims neither on nor off and accepts both commands", async () => {
  const transport = fakeTransport([{ ...desk, power: null }]);
  await open(transport);
  expect(light().getByText("Estado desconocido")).toBeVisible();
  expect(button("Encender Escritorio")).toHaveAttribute("aria-pressed", "false");
  expect(button("Apagar Escritorio")).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(button("Apagar Escritorio"));
  await settle();
  expect(transport.setPower).toHaveBeenCalledWith("desk", "off");
});

test("losing the server marks the last state as unconfirmed until it returns", async () => {
  const transport = fakeTransport([bed]);
  await open(transport);
  transport.listLights.mockRejectedValueOnce({ code: "server_unreachable" });
  await later(3000);
  expect(screen.getByText(MESSAGES.server_unreachable)).toBeVisible();
  expect(light("Velador").getByText("Sin confirmar")).toBeVisible();
  expect(light("Velador").getByText("Último estado conocido: encendida.")).toBeVisible();
  await later(3000);
  expect(light("Velador").getByText("Encendida")).toBeVisible();
  expect(screen.queryByText(MESSAGES.server_unreachable)).not.toBeInTheDocument();
});

test("polls never overlap", async () => {
  const transport = fakeTransport();
  await open(transport);
  transport.listLights.mockReturnValue(new Promise(() => {}));
  await later(30_000);
  expect(transport.listLights).toHaveBeenCalledTimes(2);
});

test("polling stops while hidden and refreshes on return", async () => {
  const transport = fakeTransport();
  await open(transport);
  setHidden(true);
  await later(30_000);
  expect(transport.listLights).toHaveBeenCalledTimes(1);

  setHidden(false);
  await settle();
  expect(transport.listLights).toHaveBeenCalledTimes(2);
  await later(3000);
  expect(transport.listLights).toHaveBeenCalledTimes(3);
});

test("the browser offers no connection screen", async () => {
  await open(fakeTransport());
  expect(screen.queryByRole("button", { name: "Conexión" })).not.toBeInTheDocument();
});

const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

test("asks for the connection, saves it and forgets the token", async () => {
  const connection = fakeConnection(null);
  const transport = { ...fakeTransport(), connection };
  const setItem = vi.spyOn(Storage.prototype, "setItem");
  await open(transport);
  expect(transport.listLights).not.toHaveBeenCalled();
  expect(screen.getByLabelText("Token")).toHaveAttribute("type", "password");

  fill("Dirección del servidor", " http://10.0.0.2:7420 ");
  fill("Token", "secreto");
  connection.save.mockRejectedValueOnce({ code: "unauthorized" });
  fireEvent.click(button("Guardar"));
  await settle();
  expect(screen.getByRole("alert")).toHaveTextContent(MESSAGES.unauthorized);

  const token = screen.getByLabelText<HTMLInputElement>("Token");
  fireEvent.click(button("Guardar"));
  await settle();
  expect(connection.save).toHaveBeenLastCalledWith("http://10.0.0.2:7420", "secreto");
  expect(token.value).toBe("");
  expect(light().getByText("Apagada")).toBeVisible();

  fireEvent.click(button("Conexión"));
  await settle();
  expect(screen.getByLabelText("Dirección del servidor")).toHaveValue("http://10.0.0.2:7420");
  expect(screen.getByLabelText("Token")).toHaveValue("");
  expect(setItem).not.toHaveBeenCalled();
  expect(document.documentElement.outerHTML).not.toContain("secreto");
});

test("a saved connection can be kept or forgotten", async () => {
  const connection = fakeConnection("http://10.0.0.2:7420");
  await open({ ...fakeTransport(), connection });
  fireEvent.click(button("Conexión"));
  await settle();
  fireEvent.click(button("Cancelar"));
  await settle();
  expect(light().getByText("Apagada")).toBeVisible();

  fireEvent.click(button("Conexión"));
  await settle();
  fireEvent.click(button("Olvidar conexión"));
  await settle();
  expect(connection.forget).toHaveBeenCalledOnce();
  expect(screen.getByLabelText("Dirección del servidor")).toHaveValue("");
  expect(screen.queryByRole("button", { name: "Cancelar" })).not.toBeInTheDocument();
});

test("not_configured while polling leads to the connection screen", async () => {
  const connection = fakeConnection("http://10.0.0.2:7420");
  const transport = { ...fakeTransport(), connection };
  await open(transport);
  connection.get.mockResolvedValue(null);
  transport.listLights.mockRejectedValueOnce({ code: "not_configured" });
  await later(3000);
  expect(screen.getByLabelText("Dirección del servidor")).toBeVisible();
});

test("an unreadable saved connection is explained on the connection screen", async () => {
  const connection = fakeConnection(null);
  connection.get.mockRejectedValueOnce({ code: "storage" });
  await open({ ...fakeTransport(), connection });
  expect(screen.getByRole("alert")).toHaveTextContent(MESSAGES.storage);
  expect(screen.getByLabelText("Dirección del servidor")).toBeVisible();
});

test("does not present an old state as current after being hidden", async () => {
  const transport = fakeTransport([bed]);
  await open(transport);
  setHidden(true);
  await settle();
  const fresh = deferred<Light[]>();
  transport.listLights.mockReturnValueOnce(fresh.promise);
  setHidden(false);
  await settle();
  expect(light("Velador").getByText("Sin confirmar")).toBeVisible();
  expect(button("Encender Velador")).toHaveAttribute("aria-pressed", "false");
  fresh.resolve([bed]);
  await settle();
  expect(light("Velador").getByText("Encendida")).toBeVisible();
});

test("a poll that ends while hidden does not make the state current", async () => {
  const transport = fakeTransport([bed]);
  await open(transport);
  const slow = deferred<Light[]>();
  transport.listLights.mockReturnValueOnce(slow.promise);
  await later(3000);
  setHidden(true);
  slow.resolve([bed]);
  await settle();
  transport.listLights.mockReturnValueOnce(deferred<Light[]>().promise);
  setHidden(false);
  await settle();
  expect(light("Velador").getByText("Sin confirmar")).toBeVisible();
});

test("scanning the server code connects without typing anything", async () => {
  const connection = fakeConnection(null);
  const scan = vi.fn(async () => {
    await connection.save("http://192.168.1.10:7420", "from-the-code");
    return true;
  });
  await open({ ...fakeTransport(), connection: { ...connection, scan } });
  fireEvent.click(button("Escanear código QR"));
  await settle();
  expect(light().getByText("Apagada")).toBeInTheDocument();
});

test("a cancelled scan changes nothing and a foreign code is explained", async () => {
  const connection = fakeConnection(null);
  const scan = vi
    .fn<() => Promise<boolean>>()
    .mockResolvedValueOnce(false)
    .mockRejectedValueOnce({ code: "invalid_qr" });
  await open({ ...fakeTransport(), connection: { ...connection, scan } });
  fireEvent.click(button("Escanear código QR"));
  await settle();
  expect(screen.getByRole("alert")).toBeEmptyDOMElement();
  fireEvent.click(button("Escanear código QR"));
  await settle();
  expect(screen.getByRole("alert")).toHaveTextContent("torolights-server pair");
  expect(connection.save).not.toHaveBeenCalled();
});

test("there is no scan button where the device cannot scan", async () => {
  await open({ ...fakeTransport(), connection: fakeConnection(null) });
  expect(screen.queryByRole("button", { name: "Escanear código QR" })).toBeNull();
});

test("cancelling a scan stays on the connection screen", async () => {
  const connection = fakeConnection("http://192.168.1.10:7420");
  const scan = vi.fn(async () => false);
  await open({ ...fakeTransport(), connection: { ...connection, scan } });
  fireEvent.click(button("Conexión"));
  fireEvent.click(button("Escanear código QR"));
  await settle();
  expect(button("Escanear código QR")).toBeInTheDocument();
});

test("renames a light and keeps the name over an older poll", async () => {
  const transport = fakeTransport();
  await open(transport);
  const slow = deferred<Light[]>();
  transport.listLights.mockReturnValueOnce(slow.promise);
  transport.listLights.mockReturnValue(new Promise(() => {}));
  await later(3000);

  expand("Escritorio");
  fireEvent.click(button("Renombrar Escritorio"));
  fill("Nombre", "Sofá");
  fireEvent.click(button("Guardar"));
  await settle();
  slow.resolve([desk]);
  await settle();
  expect(transport.renameLight).toHaveBeenCalledWith("desk", "Sofá");
  expect(screen.getByRole("region", { name: "Sofá" })).toBeVisible();
  expect(screen.queryByLabelText("Nombre")).not.toBeInTheDocument();
});

test("a rejected name is explained and can be cancelled", async () => {
  const transport = fakeTransport();
  transport.renameLight.mockRejectedValueOnce({ code: "invalid_name" });
  await open(transport);
  expand("Escritorio");
  fireEvent.click(button("Renombrar Escritorio"));
  fill("Nombre", "   ");
  fireEvent.click(button("Guardar"));
  await settle();
  expect(light().getByRole("alert")).toHaveTextContent(MESSAGES.invalid_name);
  fireEvent.click(button("Cancelar"));
  expect(screen.queryByLabelText("Nombre")).not.toBeInTheDocument();
  expect(button("Renombrar Escritorio")).toBeVisible();
});

test("one light offers no control for all", async () => {
  await open(fakeTransport([desk]));
  expect(screen.queryByRole("region", { name: "Todas" })).not.toBeInTheDocument();
});

test.each([
  ["Encender todas", "on"],
  ["Apagar todas", "off"],
])("%s sends the absolute state to every light", async (name, power) => {
  const transport = fakeTransport([desk, { ...bed, link: "offline" }]);
  await open(transport);
  fireEvent.click(button(name));
  await settle();
  expect(transport.setPower.mock.calls).toEqual([
    ["desk", power],
    ["bed", power],
  ]);
});

test("control for all shows each result and waits for every light", async () => {
  const transport = fakeTransport([desk, bed]);
  const first = deferred<Light>();
  transport.setPower.mockReturnValueOnce(first.promise);
  transport.setPower.mockRejectedValueOnce({ code: "light_offline" });
  await open(transport);
  fireEvent.click(button("Encender todas"));
  await settle();
  const all = light("Todas");
  expect(all.getByRole("listitem", { name: "Escritorio" })).toHaveTextContent("Encendiendo…");
  expect(all.getByRole("listitem", { name: "Velador" })).toHaveTextContent(MESSAGES.light_offline);
  expect(button("Apagar todas")).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(button("Apagar todas"));
  expect(transport.setPower).toHaveBeenCalledTimes(2);

  transport.listLights.mockResolvedValue([{ ...desk, power: "on" }, bed]);
  first.resolve({ ...desk, power: "on" });
  await settle();
  expect(all.getByRole("listitem", { name: "Escritorio" })).toHaveTextContent("Encendida");
  expect(button("Apagar todas")).toHaveAttribute("aria-disabled", "false");
});

const colour: Light = {
  ...desk,
  brightness: 50,
  temperature: 40,
  color: { hue: 0, saturation: 100 },
  mode: "white",
};
const white: Light = { ...bed, brightness: 80 };

const slide = (region: string, name: string, value: number) =>
  fireEvent.change(light(region).getByRole("slider", { name }), {
    target: { value: String(value) },
  });

test("offers only the controls a light supports", async () => {
  await open(fakeTransport([white]));
  expect(light("Velador").getByRole("slider", { name: "Brillo" })).toBeVisible();
  expand("Velador");
  expect(light("Velador").getByRole("slider", { name: "Brillo" })).toHaveValue("80");
  expect(light("Velador").queryByRole("slider", { name: "Temperatura" })).toBeNull();
  expect(light("Velador").queryByRole("slider", { name: "Tono" })).toBeNull();
});

test("a released control turns the light on with that value", async () => {
  const transport = fakeTransport([colour]);
  await open(transport);
  expand("Escritorio");
  slide("Escritorio", "Brillo", 20);
  await settle();
  slide("Escritorio", "Temperatura", 70);
  await settle();
  slide("Escritorio", "Tono", 200);
  await settle();
  fireEvent.click(button("Verde"));
  await settle();
  fireEvent.click(button("Luz blanca"));
  await settle();
  expect(transport.setState.mock.calls.map(([, change]) => change)).toEqual([
    { power: "on", brightness: 20 },
    { power: "on", temperature: 70 },
    { power: "on", color: { hue: 200, saturation: 100 } },
    { power: "on", color: { hue: 120, saturation: 100 } },
    { power: "on", mode: "white" },
  ]);
});

test("while a change is in flight only the latest one waits", async () => {
  const transport = fakeTransport([colour]);
  const first = deferred<Light>();
  transport.setState.mockReturnValueOnce(first.promise);
  await open(transport);
  expand("Escritorio");
  slide("Escritorio", "Brillo", 10);
  await settle();
  expect(light().getByText("Ajustando…")).toBeVisible();
  slide("Escritorio", "Brillo", 20);
  slide("Escritorio", "Temperatura", 90);
  fireEvent.click(button("Verde"));
  slide("Escritorio", "Brillo", 30);
  await settle();
  expect(transport.setState).toHaveBeenCalledTimes(1);
  first.resolve(colour);
  await settle();
  expect(transport.setState.mock.calls.map(([, change]) => change)).toEqual([
    { power: "on", brightness: 10 },
    { power: "on", brightness: 30, color: { hue: 120, saturation: 100 } },
  ]);
});

test("a failed change puts the control back and explains", async () => {
  const transport = fakeTransport([colour]);
  transport.setState.mockRejectedValueOnce({ code: "not_confirmed" });
  await open(transport);
  slide("Escritorio", "Brillo", 10);
  await settle();
  expect(light().getByRole("slider", { name: "Brillo" })).toHaveValue("50");
  expect(light().getByText(MESSAGES.not_confirmed)).toBeVisible();
});

test("controls for all send each light what it supports", async () => {
  const transport = fakeTransport([colour, white]);
  await open(transport);
  expand("Todas");
  slide("Todas", "Brillo", 25);
  await settle();
  slide("Todas", "Temperatura", 60);
  await settle();
  expect(transport.setState.mock.calls).toEqual([
    ["desk", { power: "on", brightness: 25 }],
    ["bed", { power: "on", brightness: 25 }],
    ["desk", { power: "on", temperature: 60 }],
  ]);
});

const scene = (id: string, name: string, state: LightState): Scene => ({ id, name, state });

test("a scene is trimmed to what each light supports", async () => {
  const transport = fakeTransport([colour, white]);
  transport.listScenes.mockResolvedValue([
    scene("sleep", "Dormir", { power: "on", brightness: 5, temperature: 0, mode: "white" }),
  ]);
  await open(transport);
  expand("Todas");
  fireEvent.click(light("Todas").getByRole("button", { name: "Dormir" }));
  await settle();
  expect(transport.setState.mock.calls).toEqual([
    ["desk", { power: "on", brightness: 5, temperature: 0, mode: "white" }],
    ["bed", { power: "on", brightness: 5 }],
  ]);
});

test("saves the state of a light as the user's scene", async () => {
  const transport = fakeTransport([colour]);
  await open(transport);
  expand("Escritorio");
  expect(screen.queryByRole("button", { name: "Mi escena" })).toBeNull();
  fireEvent.click(button("Guardar como mi escena"));
  await settle();
  expect(transport.saveScene).toHaveBeenCalledWith("desk");
  fireEvent.click(button("Mi escena"));
  await settle();
  expect(transport.setState.mock.calls).toEqual([["desk", { brightness: 40 }]]);
});

const timers = () => within(screen.getByRole("region", { name: "Timers" }));
const choose = (label: string, value: string) =>
  fireEvent.change(timers().getByLabelText(label), { target: { value } });
const press = async (name: string | RegExp) => {
  fireEvent.click(timers().getByRole("button", { name }));
  await settle();
};
const night: Timer = {
  id: 4,
  spec: { kind: "off", time: "23:00", days: ["mon", "fri"], enabled: true },
  next: "2026-03-02T23:00",
  running: false,
};

test("says that timers need the server computer awake", async () => {
  await open(fakeTransport());
  await show("Timers");
  expect(timers().getByText(/encendido y sin suspender/)).toBeVisible();
  expect(timers().getByText("No hay timers.")).toBeVisible();
});

test("lists timers and switches them off or deletes them", async () => {
  const transport = fakeTransport();
  transport.listTimers.mockResolvedValue([night]);
  await open(transport);
  await show("Timers");
  expect(timers().getByText("Apagar a las 23:00")).toBeVisible();
  expect(timers().getByText(/Todas · lun, vie/)).toBeVisible();
  await press("Desactivar Apagar a las 23:00");
  expect(transport.updateTimer).toHaveBeenCalledWith(4, { ...night.spec, enabled: false });
  await press("Eliminar Apagar a las 23:00");
  expect(transport.deleteTimer).toHaveBeenCalledWith(4);
  expect(timers().getByText("No hay timers.")).toBeVisible();
});

test("creates a sleep fade that starts in a while", async () => {
  const transport = fakeTransport([desk, bed]);
  await open(transport);
  await show("Timers");
  await press("Nuevo timer");
  choose("Tipo", "sleep");
  choose("Luz", "bed");
  choose("Empezar", "in");
  choose("Minutos desde ahora", "20");
  choose("Duración", "45");
  await press("Crear timer");
  expect(transport.createTimer).toHaveBeenCalledWith({
    kind: "sleep",
    light: "bed",
    in_minutes: 20,
    duration_minutes: 45,
    days: [],
    enabled: true,
  });
  expect(timers().getByText("Dormir en 20 min, durante 45 min")).toBeVisible();
});

test("creates a sunrise by the time it is complete, on chosen days", async () => {
  const transport = fakeTransport();
  await open(transport);
  await show("Timers");
  await press("Nuevo timer");
  choose("Tipo", "sunrise");
  choose("Luz completa a las", "07:15");
  await press("Lunes");
  await press("Domingo");
  await press("Crear timer");
  expect(transport.createTimer).toHaveBeenCalledWith({
    kind: "sunrise",
    time: "07:15",
    duration_minutes: 30,
    days: ["mon", "sun"],
    enabled: true,
  });
});

test("a refused timer is explained and the form stays", async () => {
  const transport = fakeTransport();
  transport.createTimer.mockRejectedValueOnce({ code: "too_many_timers" });
  await open(transport);
  await show("Timers");
  await press("Nuevo timer");
  await press("Crear timer");
  expect(timers().getByRole("alert")).toHaveTextContent("demasiados timers");
  expect(timers().getByRole("button", { name: "Crear timer" })).toBeVisible();
});

test.each([
  ["Brillo", "50%", 20, "20%"],
  ["Temperatura", "40%", 70, "70%"],
  ["Tono", "0°", 200, "200°"],
])("%s shows its value while dragging, before sending it", async (name, before, to, after) => {
  const transport = fakeTransport([colour]);
  await open(transport);
  expand("Escritorio");
  const slider = light().getByRole("slider", { name });
  expect(slider).toHaveAttribute("aria-valuetext", before);
  fireEvent.input(slider, { target: { value: String(to) } });
  expect(slider).toHaveAttribute("aria-valuetext", after);
  expect(light().getByText(after)).toBeVisible();
});

test("a failed change puts the shown percentage back", async () => {
  const transport = fakeTransport([colour]);
  transport.setState.mockRejectedValueOnce({ code: "not_confirmed" });
  await open(transport);
  slide("Escritorio", "Brillo", 10);
  await settle();
  expect(light().getByRole("slider", { name: "Brillo" })).toHaveAttribute("aria-valuetext", "50%");
});

test("advanced controls stay behind a disclosure", async () => {
  await open(fakeTransport([colour]));
  const more = button("Más ajustes de Escritorio");
  expect(more).toHaveAttribute("aria-expanded", "false");
  expect(button("Encender Escritorio")).toBeVisible();
  expect(light().getByRole("slider", { name: "Brillo" })).toBeVisible();
  for (const name of ["Verde", "Guardar como mi escena", "Renombrar Escritorio"]) {
    expect(screen.queryByRole("button", { name })).toBeNull();
  }
  fireEvent.click(more);
  expect(more).toHaveAttribute("aria-expanded", "true");
  for (const name of ["Verde", "Guardar como mi escena", "Renombrar Escritorio"]) {
    expect(button(name)).toBeVisible();
  }
});

test("the screen is split in tabs, starting on the lights", async () => {
  await open(fakeTransport());
  expect(screen.getAllByRole("tab").map((each) => each.textContent)).toEqual([
    "Luces",
    "Timers",
    "Música",
  ]);
  expect(tab("Luces")).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tabpanel", { name: "Luces" })).toBeVisible();
  expect(screen.queryByRole("region", { name: "Timers" })).toBeNull();
  await show("Música");
  expect(screen.getByRole("tabpanel", { name: "Música" })).toBeVisible();
  expect(screen.getByLabelText("Música de prueba")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Escritorio" })).toBeNull();
  expect(screen.getByText("Conectado al servidor")).toBeVisible();
});

test("tabs are reachable with the keyboard", async () => {
  await open(fakeTransport());
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key });
  tab("Luces").focus();
  for (const [key, name] of [
    ["ArrowRight", "Timers"],
    ["End", "Música"],
    ["ArrowRight", "Luces"],
    ["ArrowLeft", "Música"],
    ["Home", "Luces"],
  ]) {
    press(key);
    expect(tab(name)).toHaveFocus();
    expect(tab(name)).toHaveAttribute("aria-selected", "true");
    expect(tab(name)).toHaveAttribute("tabindex", "0");
  }
  expect(tab("Timers")).toHaveAttribute("tabindex", "-1");
});

test("switching tabs keeps state and pending commands", async () => {
  const transport = fakeTransport([colour]);
  const first = deferred<Light>();
  transport.setState.mockReturnValueOnce(first.promise);
  await open(transport);
  expand("Escritorio");
  slide("Escritorio", "Brillo", 10);
  slide("Escritorio", "Brillo", 30);
  await show("Música");
  fireEvent.change(screen.getByLabelText("Música de prueba"), { target: { value: "algo" } });
  await show("Timers");
  await press("Nuevo timer");
  choose("Tipo", "sunrise");
  first.resolve(colour);
  await settle();
  expect(transport.setState).toHaveBeenCalledTimes(2);
  await show("Luces");
  expect(button("Más ajustes de Escritorio")).toHaveAttribute("aria-expanded", "true");
  await show("Música");
  expect(screen.getByLabelText("Música de prueba")).toHaveValue("algo");
  await show("Timers");
  expect(timers().getByLabelText("Tipo")).toHaveValue("sunrise");
});

test("lights keep refreshing on every tab, timers only on theirs", async () => {
  const transport = fakeTransport();
  await open(transport);
  await later(30_000);
  expect(transport.listTimers).not.toHaveBeenCalled();
  await show("Timers");
  expect(transport.listTimers).toHaveBeenCalledTimes(1);
  await later(10_000);
  expect(transport.listTimers).toHaveBeenCalledTimes(2);
  await show("Música");
  const polls = transport.listLights.mock.calls.length;
  await later(30_000);
  expect(transport.listTimers).toHaveBeenCalledTimes(2);
  expect(transport.listLights.mock.calls.length).toBeGreaterThan(polls);
});
