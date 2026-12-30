export type Mood = "awake" | "asleep" | "lost";
export type Mascot = "ghost" | "bunny";

/** Path covering every cell of a w×h grid for which `inside` holds. */
function raster(w: number, h: number, inside: (x: number, y: number) => boolean) {
  let path = "";
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const start = x;
      while (x < w && inside(x, y)) x++;
      if (x > start) path += `M${start} ${y}h${x - start}v1h${start - x}z`;
    }
  }
  return path;
}

type Circle = [x: number, y: number, r: number];

const within = (circles: Circle[]) => (x: number, y: number) =>
  circles.some(([cx, cy, r]) => (x - cx) ** 2 + (y - cy) ** 2 < r * r);

const checker = (x: number, y: number) => (x + y) % 2 === 0;
const sparse = (x: number, y: number) => x % 2 === 0 && (y + (x % 4 ? 1 : 0)) % 2 === 0;

/** Deterministic noise, so the sky is the same on every render. */
const noise = (x: number, y: number) => {
  const n = Math.sin(x * 127.1 + y * 311.7) * 43758.5453;
  return n - Math.floor(n);
};

function cloud(w: number, h: number, circles: Circle[]) {
  const round = within(circles);
  const inside = (x: number, y: number) =>
    round(x, y) || circles.some(([cx, cy, r]) => y > cy && Math.abs(x - cx) < r);
  const core = (x: number, y: number) => inside(x - 2, y - 4) && inside(x, y);
  return {
    body: raster(w, h, inside),
    edge: raster(w, h, (x, y) => inside(x, y) && !inside(x, y - 1)),
    shade: raster(w, h, (x, y) => core(x, y) && (inside(x - 3, y - 9) || checker(x, y))),
  };
}

type Cloud = ReturnType<typeof cloud>;

const CloudArt = ({ of, className }: { of: Cloud; className: string }) => (
  <g className={className}>
    <path className="body" d={of.body} />
    <path className="shade" d={of.shade} />
    <path className="edge" d={of.edge} />
  </g>
);

const GHOST = [
  ".....kkkkkk.....",
  "...kkwwwwwwkk...",
  "..kwwwwwwwwwwk..",
  "..kwwwwwwwwwwk..",
  ".kwwwwwwwwwwwwk.",
  ".kwwwwwwwwwwwwk.",
  ".kwwwwwwwwwwwwk.",
  "kkwwwwwwwwwwwwkk",
  "kwwwwwwwwwwwwwsk",
  "kkwwwwwwwwwwwskk",
  ".kwwwwwwwwwwssk.",
  ".kwwwwwwwwwsssk.",
  ".kwskwwskkwsssk.",
  "..kk.kkk..kkkk..",
];

const BUNNY = [
  "..kkk........kkk..",
  ".kwwwk......kwwwk.",
  ".kwpwk......kwpwk.",
  ".kwpwk......kwpwk.",
  ".kwpwk......kwpwk.",
  ".kwwwkkkkkkkkwwwk.",
  ".kwwwwwwwwwwwwwwk.",
  "kwwwwwwwwwwwwwwwwk",
  "kwwwwwwwwwwwwwwwwk",
  "kwwwwwwwwwwwwwwwwk",
  "kwwwwwwwwwwwwwwwwk",
  "kwwwwwwwwwwwwwwwsk",
  ".kwwwwwwwwwwwwssk.",
  "..kkswwwwwwwsskk..",
  "....kkkkkkkkkk....",
];

const WING = [
  ".kkk......",
  "kwwwkk....",
  "kwppwwk...",
  "kwwppwwk..",
  ".kwwppwwk.",
  ".kswwppwwk",
  "..kswwwpww",
  "...kksswww",
  "....kkwwww",
  "...kwwwpww",
  "..kwppwwsk",
  "..kwpwwsk.",
  "...kwssk..",
  "....kkk...",
];
const BUTTERFLY = WING.map((row, y) => {
  const body = y > 3 && y < 12 ? "s" : ".";
  return row + body + [...row].reverse().join("");
});

const ink = (rows: string[], char: string) =>
  raster(rows[0].length, rows.length, (x, y) => rows[y][x] === char);

const inks = (rows: string[]) => ["k", "w", "s", "p"].map((char) => [char, ink(rows, char)]);

const SPRITES = {
  ghost: {
    size: [16, 14],
    paths: inks(GHOST),
    awake: "M5 5h1v2h-1zM10 5h1v2h-1zM7 7h2v1h-2z",
    asleep: "M4 6h3v1h-3zM9 6h3v1h-3z",
    blush: "M3 7h2v1h-2zM11 7h2v1h-2z",
  },
  bunny: {
    size: [18, 15],
    paths: inks(BUNNY),
    awake: "M5 8h1v2h-1zM12 8h1v2h-1zM8 10h2v1h-2z",
    asleep: "M4 9h3v1h-3zM11 9h3v1h-3zM8 10h2v1h-2z",
    blush: "M3 10h2v1h-2zM13 10h2v1h-2z",
  },
  butterfly: { size: [21, 14], paths: inks(BUTTERFLY), awake: "", asleep: "", blush: "" },
};

interface SpriteProps {
  name: keyof typeof SPRITES;
  awake?: boolean;
  className?: string;
  /** Position and size when nested inside another drawing. */
  x?: number;
  y?: number;
  width?: number;
}

export function Sprite({ name, awake = false, className = "", x, y, width }: SpriteProps) {
  const { size, paths, blush, ...face } = SPRITES[name];
  return (
    <svg
      className={`sprite ${className}`}
      viewBox={`0 0 ${size[0]} ${size[1]}`}
      x={x}
      y={y}
      width={width}
      height={width && (width * size[1]) / size[0]}
      aria-hidden="true"
    >
      {paths.map(([char, d]) => (
        <path key={char} className={`ink-${char}`} d={d} />
      ))}
      <path className="ink-p" d={blush} />
      <path className="ink-k" d={awake ? face.awake : face.asleep} />
    </svg>
  );
}

const W = 128;
const H = 56;
const MOON: Circle = [97, 19, 12];
const moon = within([MOON]);
const ring = (r: number) => within([[MOON[0], MOON[1], r]]);
const hollow = within([[103, 15, 11]]);

const SKY = {
  glow: raster(W, H, (x, y) => y >= 34 || (y >= 24 && checker(x, y))),
  horizon: raster(W, H, (x, y) => y >= 46 || (y >= 38 && checker(x, y))),
  stars: raster(W, H, (x, y) => y < 40 && noise(x, y) > 0.988 && !ring(20)(x, y)),
  halo: raster(W, H, (x, y) => ring(17)(x, y) && !moon(x, y) && checker(x, y)),
  halo2: raster(W, H, (x, y) => ring(23)(x, y) && !ring(17)(x, y) && sparse(x, y)),
  moon: raster(W, H, moon),
  crescent: raster(W, H, (x, y) => moon(x, y) && !hollow(x, y)),
  craters: raster(
    W,
    H,
    within([
      [92, 15, 2.6],
      [101, 23, 3.2],
      [94, 25, 1.8],
      [102, 13, 1.6],
    ]),
  ),
};

const BACK = cloud(W, H, [
  [70, 52, 11],
  [82, 45, 10],
  [95, 43, 12],
  [109, 47, 11],
  [122, 41, 13],
]);
const FRONT = cloud(W, H, [
  [2, 50, 13],
  [17, 54, 12],
  [32, 50, 10],
  [46, 55, 12],
  [62, 58, 11],
  [78, 60, 10],
]);

const SNORE = ink(
  [
    ".......zzzzz",
    "..........z.",
    ".........z..",
    "........z...",
    "zzzz...zzzzz",
    "..z.........",
    ".z..........",
    "zzzz........",
  ],
  "z",
);

export function SceneArt({ mood, mascot }: { mood: Mood; mascot: Mascot }) {
  return (
    <svg
      className="scene-art"
      viewBox={`0 0 ${W} ${H}`}
      preserveAspectRatio="xMidYMax slice"
      aria-hidden="true"
    >
      <path className="sky-glow" d={SKY.glow} />
      <path className="sky-horizon" d={SKY.horizon} />
      <path className="stars" d={SKY.stars} />
      <path className="halo" d={SKY.halo} />
      <path className="halo" d={SKY.halo2} />
      <path className="moon" d={SKY.moon} />
      <path className="craters" d={SKY.craters} />
      <path className="crescent" d={SKY.crescent} />
      <CloudArt of={BACK} className="cloud back" />
      <g className="mascot">
        <Sprite name={mascot} awake={mood === "awake"} x={38} y={22} width={24} />
      </g>
      <CloudArt of={FRONT} className="cloud" />
      {mood === "asleep" && <path className="snore" d={SNORE} transform="translate(64 14)" />}
    </svg>
  );
}

const SEA_W = 240;
const SEA_H = 70;
const SEA_BACK = cloud(
  SEA_W,
  SEA_H,
  Array.from({ length: 13 }, (_, i) => [i * 20, 48 - noise(i, 3) * 20, 13 + noise(i, 7) * 9]),
);
const SEA_FRONT = cloud(
  SEA_W,
  SEA_H,
  Array.from({ length: 15 }, (_, i) => [i * 17, 66 - noise(i, 1) * 14, 11 + noise(i, 5) * 8]),
);
const STARS = raster(240, 150, (x, y) => noise(x, y) > 0.9945);

/** The page itself: a night over a sea of clouds, brighter while any light is on. */
export function Backdrop() {
  return (
    <div className="backdrop" aria-hidden="true">
      <svg className="page-stars" viewBox="0 0 240 150" preserveAspectRatio="xMidYMid slice">
        <path className="stars" d={STARS} />
      </svg>
      <div className="halftone" />
      <svg
        className="sea"
        viewBox={`0 0 ${SEA_W} ${SEA_H}`}
        preserveAspectRatio="xMidYMax slice"
      >
        <CloudArt of={SEA_BACK} className="cloud back" />
      </svg>
      <Sprite name="bunny" className="page-bunny" />
      <svg
        className="sea"
        viewBox={`0 0 ${SEA_W} ${SEA_H}`}
        preserveAspectRatio="xMidYMax slice"
      >
        <CloudArt of={SEA_FRONT} className="cloud" />
      </svg>
      <p className="boxed" lang="ja">
        よる
      </p>
      <p className="vertical" lang="ja">
        ひかりとゆめ
      </p>
      <Sprite name="butterfly" className="butterfly" />
    </div>
  );
}
