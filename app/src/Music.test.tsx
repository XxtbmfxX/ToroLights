import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Music } from "./Music";

type MusicStatus = Record<string, unknown>;

const core = vi.hoisted(() => ({ isTauri: vi.fn(), invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => core);

const idle: MusicStatus = {
  running: false,
  silent: false,
  art: false,
  levels: { bass: 0, mid: 0, treble: 0 },
  color: null,
  ended: null,
};
const playing: MusicStatus = {
  ...idle,
  running: true,
  levels: { bass: 0.5, mid: 0.25, treble: 0 },
  color: { hue: 200, saturation: 90, brightness: 40 },
};

let status: MusicStatus;
let access: boolean | null;
let refusal: { code: string } | undefined;

const later = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const pc = () => screen.getByRole("button", { name: "Audio del PC" });
const phone = () => screen.getByRole("button", { name: "Audio del teléfono" });
const called = (command: string) => core.invoke.mock.calls.filter(([c]) => c === command).length;

beforeEach(() => {
  vi.useFakeTimers();
  status = idle;
  access = null;
  refusal = undefined;
  core.isTauri.mockReturnValue(true);
  core.invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === "music_status") return status;
    if (command === "notification_access") return access;
    if (command === "start_music") {
      if (refusal) throw refusal;
      status = playing;
    }
    if (command === "stop_music") status = idle;
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const onAndroid = () =>
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Linux; Android 13)");

test("in the browser both buttons are disabled and explained", async () => {
  core.isTauri.mockReturnValue(false);
  render(<Music />);
  await later();
  expect(pc()).toBeDisabled();
  expect(phone()).toBeDisabled();
  expect(screen.getByText(/en el navegador no se puede capturar/i)).toBeInTheDocument();
  expect(core.invoke).not.toHaveBeenCalled();
});

test("always warns that it is experimental and about photosensitivity", async () => {
  render(<Music />);
  await later();
  expect(screen.getByText(/experimental/i)).toBeInTheDocument();
  expect(screen.getByText(/fotosensib/i)).toBeInTheDocument();
});

test("on the PC it starts, previews and stops", async () => {
  render(<Music />);
  await later();
  expect(phone()).toBeDisabled();
  fireEvent.click(pc());
  await later(250);
  expect(screen.getByRole("meter", { name: "Graves" })).toHaveAttribute("value", "0.5");
  expect(screen.getByText("Brillo 40 %")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Detener" }));
  await later(250);
  expect(called("stop_music")).toBe(1);
  expect(screen.queryByRole("meter")).not.toBeInTheDocument();
});

test("on a phone without notification access it offers the settings", async () => {
  onAndroid();
  access = false;
  render(<Music />);
  await later();
  expect(pc()).toBeDisabled();
  expect(phone()).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Abrir acceso a notificaciones" }));
  await later();
  expect(called("open_notification_access")).toBe(1);
  // Coming back from the settings.
  access = true;
  fireEvent.focus(window);
  await later();
  expect(screen.queryByRole("button", { name: /acceso a notificaciones/ })).toBeNull();
});

test("says when the colours come from the art because there is no audio", async () => {
  onAndroid();
  access = true;
  render(<Music />);
  await later();
  fireEvent.click(phone());
  status = { ...playing, silent: true, art: true };
  await later(250);
  expect(screen.getByText(/siguen los colores de la carátula/)).toBeInTheDocument();
});

test("says when nothing is heard", async () => {
  render(<Music />);
  await later();
  fireEvent.click(pc());
  status = { ...playing, silent: true };
  await later(250);
  expect(screen.getByText(/no se está recibiendo audio/i)).toBeInTheDocument();
});

test("explains a refusal and why a session ended", async () => {
  refusal = { code: "unsupported" };
  render(<Music />);
  await later();
  fireEvent.click(pc());
  await later();
  expect(screen.getByRole("alert")).toHaveTextContent(/admita color/);
  refusal = undefined;
  fireEvent.click(pc());
  await later(250);
  status = { ...idle, ended: "sync_ended" };
  await later(250);
  expect(screen.getByRole("alert")).toHaveTextContent(/orden manual o un timer/);
});
