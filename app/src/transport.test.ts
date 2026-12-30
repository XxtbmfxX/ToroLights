import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import { browserTransport, errorCode, tauriTransport } from "./transport";

afterEach(() => {
  vi.unstubAllGlobals();
  clearMocks();
});

const answer = (status: number, body: string) => {
  const fetch = vi.fn(async (_path: string, _init?: RequestInit) => new Response(body, { status }));
  vi.stubGlobal("fetch", fetch);
  return fetch;
};

test("browser sends absolute power to the same origin, without credentials of its own", async () => {
  const light = { id: "a/b", name: "Escritorio", power: "on", link: "online" };
  const fetch = answer(200, JSON.stringify(light));

  await expect(browserTransport.setPower("a/b", "on")).resolves.toEqual(light);

  const [path, init] = fetch.mock.calls[0];
  expect(path).toBe("/api/lights/a%2Fb/power");
  expect(init).toMatchObject({ method: "PUT", body: '{"power":"on"}' });
  expect(new Headers(init?.headers).has("Authorization")).toBe(false);
});

test("browser renames through the same origin", async () => {
  const light = { id: "a/b", name: "Sofá", power: "on", link: "online" };
  const fetch = answer(200, JSON.stringify(light));
  await expect(browserTransport.renameLight("a/b", "Sofá")).resolves.toEqual(light);
  const [path, init] = fetch.mock.calls[0];
  expect(path).toBe("/api/lights/a%2Fb/name");
  expect(init).toMatchObject({ method: "PUT", body: '{"name":"Sofá"}' });
});

test("browser sends partial states and scenes to the same origin", async () => {
  const fetch = answer(200, "{}");
  await browserTransport.setState("desk", { brightness: 30 });
  await browserTransport.saveScene("desk");
  fetch.mockResolvedValueOnce(new Response("[]"));
  await expect(browserTransport.listScenes()).resolves.toEqual([]);
  expect(fetch.mock.calls.map(([path, init]) => [path, init?.method, init?.body])).toEqual([
    ["/api/lights/desk/state", "PUT", '{"brightness":30}'],
    ["/api/scenes/custom", "PUT", '{"light":"desk"}'],
    ["/api/scenes", undefined, undefined],
  ]);
});

test("browser manages timers on the same origin", async () => {
  const fetch = answer(200, "[]");
  const spec = { kind: "off", time: "23:00", days: [], enabled: true } as const;
  await browserTransport.listTimers();
  fetch.mockResolvedValueOnce(new Response("{}"));
  await browserTransport.createTimer(spec);
  fetch.mockResolvedValueOnce(new Response("{}"));
  await browserTransport.updateTimer(3, spec);
  fetch.mockResolvedValueOnce(new Response("[]"));
  await browserTransport.deleteTimer(3);
  const body = JSON.stringify(spec);
  expect(fetch.mock.calls.map(([path, init]) => [path, init?.method, init?.body])).toEqual([
    ["/api/timers", undefined, undefined],
    ["/api/timers", "POST", body],
    ["/api/timers/3", "PUT", body],
    ["/api/timers/3", "DELETE", undefined],
  ]);
});

test("browser keeps the server's error code", async () => {
  answer(503, '{"code":"light_offline","message":"x"}');
  await expect(browserTransport.setPower("desk", "on")).rejects.toEqual({ code: "light_offline" });
});

test("browser reports an unreachable server when the proxy or the network fails", async () => {
  answer(500, "");
  await expect(browserTransport.listLights()).rejects.toEqual({ code: "server_unreachable" });
  vi.stubGlobal("fetch", () => Promise.reject(new TypeError("Failed to fetch")));
  await expect(browserTransport.listLights()).rejects.toEqual({ code: "server_unreachable" });
});

test("browser reports a timeout", async () => {
  vi.stubGlobal("fetch", () => Promise.reject(new DOMException("x", "TimeoutError")));
  await expect(browserTransport.listLights()).rejects.toEqual({ code: "timeout" });
});

test("tauri uses the documented commands and arguments", async () => {
  const calls: unknown[] = [];
  mockIPC((command, args) => void calls.push([command, args]));

  await tauriTransport.listLights();
  await tauriTransport.setPower("desk", "off");
  await tauriTransport.renameLight("desk", "Sofá");
  await tauriTransport.setState("desk", { temperature: 5 });
  await tauriTransport.listScenes();
  await tauriTransport.saveScene("desk");
  const spec = { kind: "on", time: "07:00", days: [], enabled: true } as const;
  await tauriTransport.listTimers();
  await tauriTransport.createTimer(spec);
  await tauriTransport.updateTimer(3, spec);
  await tauriTransport.deleteTimer(3);
  await tauriTransport.connection!.get();
  await tauriTransport.connection!.save("http://10.0.0.2:7420", "t");
  await tauriTransport.connection!.forget();

  expect(calls).toEqual([
    ["list_lights", {}],
    ["set_power", { id: "desk", power: "off" }],
    ["rename_light", { id: "desk", name: "Sofá" }],
    ["set_state", { id: "desk", change: { temperature: 5 } }],
    ["list_scenes", {}],
    ["save_scene", { light: "desk" }],
    ["list_timers", {}],
    ["create_timer", { spec: { kind: "on", time: "07:00", days: [], enabled: true } }],
    ["update_timer", { id: 3, spec: { kind: "on", time: "07:00", days: [], enabled: true } }],
    ["delete_timer", { id: 3 }],
    ["get_connection", {}],
    ["save_connection", { address: "http://10.0.0.2:7420", token: "t" }],
    ["forget_connection", {}],
  ]);
});

test("unknown failures count as internal", () => {
  expect(errorCode("boom")).toBe("internal");
  expect(errorCode(null)).toBe("internal");
  expect(errorCode({ code: "new_code" })).toBe("internal");
});
