import { useEffect, useId, useRef, useState } from "react";
import { errorText } from "./messages";
import { errorCode } from "./transport";
import type { ErrorCode, Light, LightState, Scene } from "./transport";

type Adjust = (id: string, change: LightState) => void;

const SWATCHES = [
  ["Rojo", 0],
  ["Naranja", 30],
  ["Amarillo", 55],
  ["Verde", 120],
  ["Celeste", 190],
  ["Azul", 230],
  ["Morado", 275],
  ["Rosa", 325],
] as const;

interface SliderProps {
  label: string;
  className?: string;
  min: number;
  max: number;
  value: number;
  unit: "%" | "°";
  /** Changing it puts the control back to `value`. */
  reset?: string;
  onRelease: (value: number) => void;
}

function Slider(props: SliderProps) {
  const { label, className, min, max, value, unit, reset, onRelease } = props;
  const id = useId();
  /** Follows the thumb while dragging, before anything is sent. */
  const [shown, setShown] = useState(value);
  const input = useRef<HTMLInputElement>(null);
  const release = useRef(onRelease);
  release.current = onRelease;

  // React's `onChange` fires while dragging; the native event only on release.
  useEffect(() => {
    const element = input.current!;
    const changed = () => {
      setShown(Number(element.value));
      release.current(Number(element.value));
    };
    element.addEventListener("change", changed);
    return () => element.removeEventListener("change", changed);
  }, []);

  useEffect(() => {
    input.current!.value = String(value);
    setShown(value);
  }, [value, reset]);

  return (
    <div className="slider">
      <div className="slider-head">
        <label htmlFor={id}>{label}</label>
        <span aria-hidden="true">
          {shown}
          {unit}
        </span>
      </div>
      <input
        id={id}
        ref={input}
        type="range"
        className={className}
        min={min}
        max={max}
        defaultValue={value}
        aria-valuetext={`${shown}${unit}`}
        onInput={(event) => setShown(Number(event.currentTarget.value))}
      />
    </div>
  );
}

interface ControlsProps {
  /** The lights these controls drive. Each gets only what it supports. */
  lights: Light[];
  reset?: string;
  onAdjust: Adjust;
}

// Adjusting a light that is off would show nothing, so it is switched on too.
const applyTo = (onAdjust: Adjust, targets: Light[], change: LightState) =>
  targets.forEach((light) => onAdjust(light.id, { power: "on", ...change }));

export function Brightness({ lights, reset, onAdjust }: ControlsProps) {
  const dimmable = lights.filter((light) => light.brightness !== undefined);
  if (!dimmable.length) return null;

  return (
    <div className="controls">
      <Slider
        label="Brillo"
        unit="%"
        min={1}
        max={100}
        value={dimmable[0].brightness!}
        reset={reset}
        onRelease={(brightness) => applyTo(onAdjust, dimmable, { brightness })}
      />
    </div>
  );
}

export const hasColorControls = (lights: Light[]) =>
  lights.some((light) => light.temperature !== undefined || light.color);

export function ColorControls({ lights, reset, onAdjust }: ControlsProps) {
  const tunable = lights.filter((light) => light.temperature !== undefined);
  const colored = lights.filter((light) => light.color);
  if (!hasColorControls(lights)) return null;

  const apply = (targets: Light[], change: LightState) => applyTo(onAdjust, targets, change);
  const paint = (hue: number) => apply(colored, { color: { hue, saturation: 100 } });

  return (
    <div className="controls">
      {tunable.length > 0 && (
        <Slider
          label="Temperatura"
          unit="%"
          className="temperature"
          min={0}
          max={100}
          value={tunable[0].temperature!}
          reset={reset}
          onRelease={(temperature) => apply(tunable, { temperature })}
        />
      )}
      {colored.length > 0 && (
        <>
          <Slider
            label="Tono"
            unit="°"
            className="hue"
            min={0}
            max={359}
            value={colored[0].color!.hue}
            reset={reset}
            onRelease={paint}
          />
          <div className="swatches" role="group" aria-label="Colores">
            {SWATCHES.map(([name, hue]) => (
              <button
                key={name}
                type="button"
                className="swatch"
                aria-label={name}
                title={name}
                style={{ background: `hsl(${hue} 90% 55%)` }}
                onClick={() => paint(hue)}
              />
            ))}
          </div>
          <button type="button" className="button" onClick={() => apply(colored, { mode: "white" })}>
            Luz blanca
          </button>
        </>
      )}
    </div>
  );
}

/** What of a scene a light can take. */
function fit({ power, brightness, temperature, color, mode }: LightState, light: Light) {
  const change: LightState = {};
  if (power) change.power = power;
  if (brightness !== undefined && light.brightness !== undefined) change.brightness = brightness;
  if (temperature !== undefined && light.temperature !== undefined) {
    change.temperature = temperature;
  }
  if (color && light.color) change.color = color;
  // Only colour bulbs have something to switch between.
  if (mode && light.color) change.mode = mode;
  return change;
}

interface ScenesProps {
  scenes: Scene[];
  lights: Light[];
  onAdjust: Adjust;
  onSave?: () => Promise<void>;
}

export function Scenes({ scenes, lights, onAdjust, onSave }: ScenesProps) {
  const [result, setResult] = useState<"saved" | ErrorCode>();
  if (!lights.length || (!scenes.length && !onSave)) return null;

  const apply = (scene: Scene) => {
    setResult(undefined);
    for (const light of lights) {
      const change = fit(scene.state, light);
      if (Object.keys(change).length) onAdjust(light.id, change);
    }
  };

  const save = async () => {
    setResult(undefined);
    try {
      await onSave!();
      setResult("saved");
    } catch (error) {
      setResult(errorCode(error));
    }
  };

  return (
    <div className="scenes">
      <div className="connect-actions" role="group" aria-label="Escenas">
        {scenes.map((scene) => (
          <button key={scene.id} type="button" className="button" onClick={() => apply(scene)}>
            {scene.name}
          </button>
        ))}
        {onSave && (
          <button type="button" className="button quiet" onClick={() => void save()}>
            Guardar como mi escena
          </button>
        )}
      </div>
      {result && (
        <p className="connect-error" role="alert">
          {result === "saved" ? "Escena guardada." : errorText[result]}
        </p>
      )}
    </div>
  );
}
