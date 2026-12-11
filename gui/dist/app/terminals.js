// ── Terminals ───────────────────────────────────────────────────

// ── Themes ──────────────────────────────────────────────────────
// A theme drives the CSS custom properties in style.css *and* the xterm
// palette, so the chrome and the terminals always agree. Only the colours
// below are per-theme; everything derivable is derived (see applyTheme):
// the status palette from the semantic colours, `on-accent` from the
// accent's luminance, and the 8 bright ANSI slots from the 8 base ones.
//
// `ansi` is [black, red, green, yellow, blue, magenta, cyan, white]. Omit it
// to keep xterm's built-in palette (clash dark does, so its terminals look
// exactly as they always have).

const THEMES = {
  "clash-dark": {
    label: "clash dark",
    dark: true,
    ui: {
      bg: "#141414",
      "bg-sidebar": "#1b1b1d",
      "bg-hover": "#242428",
      "bg-active": "#2c2c31",
      "bg-raised": "#1f1f23",
      border: "#2a2a2e",
      fg: "#d4d4d8",
      "fg-dim": "#76767e",
      accent: "#e8a33d",
      green: "#4ec975",
      red: "#e5534b",
      blue: "#539bf5",
      purple: "#b083f0",
      // The one theme with a hand-tuned status palette (it mirrors the TUI's
      // theme.rs); every other theme derives these from its semantic colours.
      "st-running": "#82c396",
      "st-thinking": "#91afd2",
      "st-waiting": "#d2be78",
      "st-starting": "#a591d7",
      "st-prompting": "#d29187",
      "st-idle": "#5f5873",
      "st-error": "#c88287",
    },
    selection: "#3a3a40",
  },
  "clash-light": {
    label: "clash light",
    dark: false,
    ui: {
      bg: "#fbfaf8",
      "bg-sidebar": "#f3f1ed",
      "bg-hover": "#e9e5df",
      "bg-active": "#ded9d1",
      "bg-raised": "#ffffff",
      border: "#dcd6cd",
      fg: "#26241f",
      "fg-dim": "#6e6960",
      accent: "#b0741a",
      green: "#17803d",
      red: "#c02b28",
      blue: "#1f6feb",
      purple: "#7b3fd4",
    },
    ansi: ["#3b3833", "#c02b28", "#17803d", "#96700f", "#1f6feb", "#7b3fd4", "#0f7c8c", "#e9e5df"],
  },
  "solarized-dark": {
    label: "Solarized Dark",
    dark: true,
    ui: {
      bg: "#002b36",
      "bg-sidebar": "#01222b",
      "bg-hover": "#073642",
      "bg-active": "#0b4a59",
      "bg-raised": "#073642",
      border: "#0d4b59",
      fg: "#93a1a1",
      "fg-dim": "#657b83",
      accent: "#b58900",
      green: "#859900",
      red: "#dc322f",
      blue: "#268bd2",
      purple: "#6c71c4",
    },
    ansi: ["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5"],
  },
  "solarized-light": {
    label: "Solarized Light",
    dark: false,
    ui: {
      bg: "#fdf6e3",
      "bg-sidebar": "#f4edda",
      "bg-hover": "#eee8d5",
      "bg-active": "#ded8c4",
      "bg-raised": "#fffdf6",
      border: "#ded8c6",
      fg: "#586e75",
      "fg-dim": "#93a1a1",
      accent: "#b58900",
      green: "#859900",
      red: "#dc322f",
      blue: "#268bd2",
      purple: "#6c71c4",
    },
    ansi: ["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5"],
  },
  nord: {
    label: "Nord",
    dark: true,
    ui: {
      bg: "#2e3440",
      "bg-sidebar": "#292e39",
      "bg-hover": "#3b4252",
      "bg-active": "#434c5e",
      "bg-raised": "#3b4252",
      border: "#3b4252",
      fg: "#d8dee9",
      "fg-dim": "#7b88a1",
      accent: "#88c0d0",
      green: "#a3be8c",
      red: "#bf616a",
      blue: "#81a1c1",
      purple: "#b48ead",
    },
    ansi: ["#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0"],
  },
  "tokyo-night": {
    label: "Tokyo Night",
    dark: true,
    ui: {
      bg: "#1a1b26",
      "bg-sidebar": "#16161e",
      "bg-hover": "#24283b",
      "bg-active": "#2f334d",
      "bg-raised": "#1f2335",
      border: "#292e42",
      fg: "#c0caf5",
      "fg-dim": "#6b7396",
      accent: "#7aa2f7",
      green: "#9ece6a",
      red: "#f7768e",
      blue: "#7dcfff",
      purple: "#bb9af7",
    },
    ansi: ["#32344a", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5"],
  },
  "catppuccin-mocha": {
    label: "Catppuccin Mocha",
    dark: true,
    ui: {
      bg: "#1e1e2e",
      "bg-sidebar": "#181825",
      "bg-hover": "#313244",
      "bg-active": "#45475a",
      "bg-raised": "#232334",
      border: "#313244",
      fg: "#cdd6f4",
      "fg-dim": "#9399b2",
      accent: "#cba6f7",
      green: "#a6e3a1",
      red: "#f38ba8",
      blue: "#89b4fa",
      purple: "#cba6f7",
    },
    ansi: ["#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de"],
  },
  "catppuccin-latte": {
    label: "Catppuccin Latte",
    dark: false,
    ui: {
      bg: "#eff1f5",
      "bg-sidebar": "#e6e9ef",
      "bg-hover": "#dce0e8",
      "bg-active": "#ccd0da",
      "bg-raised": "#ffffff",
      border: "#ccd0da",
      fg: "#4c4f69",
      "fg-dim": "#7c7f93",
      accent: "#8839ef",
      green: "#40a02b",
      red: "#d20f39",
      blue: "#1e66f5",
      purple: "#8839ef",
    },
    ansi: ["#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be"],
  },
  "gruvbox-dark": {
    label: "Gruvbox Dark",
    dark: true,
    ui: {
      bg: "#282828",
      "bg-sidebar": "#1d2021",
      "bg-hover": "#3c3836",
      "bg-active": "#504945",
      "bg-raised": "#32302f",
      border: "#3c3836",
      fg: "#ebdbb2",
      "fg-dim": "#a89984",
      accent: "#fabd2f",
      green: "#b8bb26",
      red: "#fb4934",
      blue: "#83a598",
      purple: "#d3869b",
    },
    ansi: ["#3c3836", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2"],
  },
  dracula: {
    label: "Dracula",
    dark: true,
    ui: {
      bg: "#282a36",
      "bg-sidebar": "#21222c",
      "bg-hover": "#343746",
      "bg-active": "#44475a",
      "bg-raised": "#2f3140",
      border: "#3a3d4d",
      fg: "#f8f8f2",
      "fg-dim": "#6272a4",
      accent: "#bd93f9",
      green: "#50fa7b",
      red: "#ff5555",
      blue: "#8be9fd",
      purple: "#ff79c6",
    },
    ansi: ["#44475a", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2"],
  },
  "one-dark": {
    label: "One Dark",
    dark: true,
    ui: {
      bg: "#282c34",
      "bg-sidebar": "#21252b",
      "bg-hover": "#2c313a",
      "bg-active": "#3a3f4b",
      "bg-raised": "#2c313a",
      border: "#3a3f4b",
      fg: "#abb2bf",
      "fg-dim": "#7f848e",
      accent: "#61afef",
      green: "#98c379",
      red: "#e06c75",
      blue: "#56b6c2",
      purple: "#c678dd",
    },
    ansi: ["#3f4451", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf"],
  },
  "github-light": {
    label: "GitHub Light",
    dark: false,
    ui: {
      bg: "#ffffff",
      "bg-sidebar": "#f6f8fa",
      "bg-hover": "#eaeef2",
      "bg-active": "#dfe3e8",
      "bg-raised": "#ffffff",
      border: "#d0d7de",
      fg: "#1f2328",
      "fg-dim": "#636c76",
      accent: "#0969da",
      green: "#1a7f37",
      red: "#cf222e",
      blue: "#0969da",
      purple: "#8250df",
    },
    ansi: ["#24292f", "#cf222e", "#1a7f37", "#9a6700", "#0969da", "#8250df", "#1b7c83", "#6e7781"],
  },
  aubergine: {
    label: "Aubergine",
    dark: true,
    ui: {
      bg: "#19151c",
      "bg-sidebar": "#3f0e40",
      "bg-hover": "#4d2350",
      "bg-active": "#5c2b60",
      "bg-raised": "#251b29",
      border: "#3d2a43",
      fg: "#ece4ee",
      "fg-dim": "#ab97b1",
      accent: "#ecb22e",
      green: "#2bac76",
      red: "#e01e5a",
      blue: "#36c5f0",
      purple: "#c38bd9",
    },
    // Two-stop gradients: the chrome fades top → bottom (left → right along
    // the top bar), the accent fills fade corner to corner.
    gradient: { chrome: ["#4a154b", "#26092a"], accent: ["#ecb22e", "#e8743b"] },
    selection: "#5a3a63",
    ansi: ["#2c2230", "#e01e5a", "#2bac76", "#ecb22e", "#36c5f0", "#c38bd9", "#5fd4c8", "#d9cfdc"],
  },
  ember: {
    label: "Ember",
    dark: true,
    ui: {
      bg: "#171311",
      "bg-sidebar": "#1e1916",
      "bg-hover": "#2a231f",
      "bg-active": "#352c27",
      "bg-raised": "#221c19",
      border: "#332a25",
      fg: "#e6dcd3",
      "fg-dim": "#8f8178",
      accent: "#f07b3f",
      green: "#8cc265",
      red: "#e5534b",
      blue: "#6ea8d8",
      purple: "#c58fd1",
    },
    selection: "#4a3a31",
    ansi: ["#2e2622", "#e5534b", "#8cc265", "#e7b75a", "#6ea8d8", "#c58fd1", "#6cc4b3", "#e6dcd3"],
  },
  forest: {
    label: "Forest",
    dark: true,
    ui: {
      bg: "#121714",
      "bg-sidebar": "#18201b",
      "bg-hover": "#212b25",
      "bg-active": "#2a362f",
      "bg-raised": "#1c2520",
      border: "#2a352e",
      fg: "#d5e0d6",
      "fg-dim": "#7d8f82",
      accent: "#a5d36b",
      green: "#5fbf7f",
      red: "#e06a5f",
      blue: "#6aa9d9",
      purple: "#b693d6",
    },
    selection: "#34443a",
    ansi: ["#26302a", "#e06a5f", "#5fbf7f", "#d8c26a", "#6aa9d9", "#b693d6", "#5ec2b5", "#d5e0d6"],
  },
  "deep-sea": {
    label: "Deep Sea",
    dark: true,
    ui: {
      bg: "#0d1619",
      "bg-sidebar": "#111d21",
      "bg-hover": "#182a30",
      "bg-active": "#1f363d",
      "bg-raised": "#14232a",
      border: "#1f3339",
      fg: "#cfe3e6",
      "fg-dim": "#6f8f96",
      accent: "#3cc8d0",
      green: "#5cc98c",
      red: "#ef6b73",
      blue: "#5aa6f0",
      purple: "#a68cf0",
    },
    selection: "#25444c",
    ansi: ["#1a2c32", "#ef6b73", "#5cc98c", "#e3c36b", "#5aa6f0", "#a68cf0", "#3cc8d0", "#cfe3e6"],
  },
  midnight: {
    label: "Midnight",
    dark: true,
    ui: {
      bg: "#0b0c14",
      "bg-sidebar": "#10121c",
      "bg-hover": "#191c2b",
      "bg-active": "#222639",
      "bg-raised": "#141725",
      border: "#1f2233",
      fg: "#dcdff0",
      "fg-dim": "#737998",
      accent: "#9d7cff",
      green: "#5fd08a",
      red: "#ff6b81",
      blue: "#5ea4ff",
      purple: "#d17cff",
    },
    selection: "#2c3150",
    ansi: ["#1c1f30", "#ff6b81", "#5fd08a", "#f0c76a", "#5ea4ff", "#d17cff", "#58d3d8", "#dcdff0"],
  },
  dusk: {
    label: "Dusk",
    dark: true,
    ui: {
      bg: "#251b31",
      "bg-sidebar": "#2d1a40",
      "bg-hover": "#402c58",
      "bg-active": "#4f376c",
      "bg-raised": "#302341",
      border: "#4b3863",
      fg: "#f0e8f5",
      "fg-dim": "#b09fc2",
      accent: "#ff8a65",
      green: "#4cc38a",
      red: "#ff5c7a",
      blue: "#6cb6ff",
      purple: "#c792ea",
    },
    gradient: { chrome: ["#301c54", "#541f47"], accent: ["#ff9a5a", "#ff5c8a"] },
    selection: "#583f72",
    ansi: ["#3e2f4e", "#ff5c7a", "#4cc38a", "#ffc46b", "#6cb6ff", "#c792ea", "#5fd1c9", "#e2d8ea"],
  },
  aurora: {
    label: "Aurora",
    dark: true,
    ui: {
      bg: "#112022",
      "bg-sidebar": "#123432",
      "bg-hover": "#1b403f",
      "bg-active": "#245150",
      "bg-raised": "#172a2c",
      border: "#264244",
      fg: "#e4f3f0",
      "fg-dim": "#93b5af",
      accent: "#5eead4",
      green: "#4ade80",
      red: "#f87171",
      blue: "#60a5fa",
      purple: "#a78bfa",
    },
    gradient: { chrome: ["#0f3d3b", "#1f1d4d"], accent: ["#34d399", "#22d3ee"] },
    selection: "#2a5052",
    ansi: ["#25393b", "#f87171", "#4ade80", "#facc15", "#60a5fa", "#a78bfa", "#2dd4bf", "#d7e9e5"],
  },
  nebula: {
    label: "Nebula",
    dark: true,
    ui: {
      bg: "#17152b",
      "bg-sidebar": "#1f1b3d",
      "bg-hover": "#2b2550",
      "bg-active": "#382f63",
      "bg-raised": "#1f1c37",
      border: "#332e52",
      fg: "#ebe9f8",
      "fg-dim": "#9d99c2",
      accent: "#7dd3fc",
      green: "#6ee7b7",
      red: "#fb7185",
      blue: "#818cf8",
      purple: "#f0abfc",
    },
    gradient: { chrome: ["#1f1c4e", "#4c1a45"], accent: ["#38bdf8", "#c084fc"] },
    selection: "#3d3669",
    ansi: ["#2c2848", "#fb7185", "#6ee7b7", "#fcd34d", "#818cf8", "#f0abfc", "#67e8f9", "#dfdcf2"],
  },
  sunset: {
    label: "Sunset",
    dark: true,
    ui: {
      bg: "#211618",
      "bg-sidebar": "#3a1722",
      "bg-hover": "#47212b",
      "bg-active": "#572b35",
      "bg-raised": "#2b1c1f",
      border: "#47292e",
      fg: "#f7ebe6",
      "fg-dim": "#bc9e98",
      accent: "#ff9f5a",
      green: "#7bd88f",
      red: "#ff6b6b",
      blue: "#7ab8ff",
      purple: "#e29bd0",
    },
    gradient: { chrome: ["#4c1528", "#5c2c14"], accent: ["#ffc24b", "#ff5f6d"] },
    selection: "#5e353c",
    ansi: ["#382529", "#ff6b6b", "#7bd88f", "#ffd166", "#7ab8ff", "#e29bd0", "#6fd6c8", "#eedfda"],
  },
  glacier: {
    label: "Glacier",
    dark: true,
    ui: {
      bg: "#111c27",
      "bg-sidebar": "#10283b",
      "bg-hover": "#17344d",
      "bg-active": "#1f425f",
      "bg-raised": "#162330",
      border: "#21374b",
      fg: "#e4eef7",
      "fg-dim": "#90a9c0",
      accent: "#7dd3fc",
      green: "#5fd39a",
      red: "#ff7a8a",
      blue: "#93c5fd",
      purple: "#c4b5fd",
    },
    gradient: { chrome: ["#0c2036", "#0e3e52"], accent: ["#7dd3fc", "#a5b4fc"] },
    selection: "#234866",
    ansi: ["#1f2e3d", "#ff7a8a", "#5fd39a", "#f5cf6b", "#93c5fd", "#c4b5fd", "#67e8f9", "#d7e4f0"],
  },
  "high-contrast-dark": {
    label: "High Contrast Dark",
    dark: true,
    ui: {
      bg: "#000000",
      "bg-sidebar": "#0a0a0a",
      "bg-hover": "#1c1c1c",
      "bg-active": "#2a2a2a",
      "bg-raised": "#111111",
      border: "#5a5a5a",
      fg: "#ffffff",
      "fg-dim": "#bdbdbd",
      accent: "#ffd60a",
      green: "#3ddc84",
      red: "#ff5c5c",
      blue: "#66b3ff",
      purple: "#d699ff",
    },
    selection: "#444444",
    ansi: ["#3a3a3a", "#ff5c5c", "#3ddc84", "#ffd60a", "#66b3ff", "#d699ff", "#4de0e0", "#ffffff"],
  },
  paper: {
    label: "Paper",
    dark: false,
    ui: {
      bg: "#faf7f0",
      "bg-sidebar": "#f2ede2",
      "bg-hover": "#e8e1d3",
      "bg-active": "#ddd4c2",
      "bg-raised": "#fffdf8",
      border: "#ddd4c4",
      fg: "#2a2622",
      "fg-dim": "#75695c",
      accent: "#2f5fa8",
      green: "#2d7a3e",
      red: "#b8322a",
      blue: "#2f5fa8",
      purple: "#7646b8",
    },
    ansi: ["#3a342d", "#b8322a", "#2d7a3e", "#8f6a12", "#2f5fa8", "#7646b8", "#1f7a7a", "#e8e1d3"],
  },
  mint: {
    label: "Mint",
    dark: false,
    ui: {
      bg: "#f6fbf8",
      "bg-sidebar": "#ecf5ef",
      "bg-hover": "#dfece4",
      "bg-active": "#d1e3d8",
      "bg-raised": "#ffffff",
      border: "#d3e3d9",
      fg: "#1f2a24",
      "fg-dim": "#5f7468",
      accent: "#0f8a6a",
      green: "#1f8a3f",
      red: "#c4372f",
      blue: "#2368c4",
      purple: "#7a46c0",
    },
    ansi: ["#2a3530", "#c4372f", "#1f8a3f", "#8c6d0f", "#2368c4", "#7a46c0", "#0f7f86", "#dfece4"],
  },
  daybreak: {
    label: "Daybreak",
    dark: false,
    ui: {
      bg: "#fdf8f6",
      "bg-sidebar": "#f7ece8",
      "bg-hover": "#f0e0da",
      "bg-active": "#e8d2ca",
      "bg-raised": "#ffffff",
      border: "#e7d6cf",
      fg: "#2b2230",
      "fg-dim": "#7a6a76",
      accent: "#e0603f",
      green: "#23854a",
      red: "#c62f45",
      blue: "#2a6fd1",
      purple: "#8a45c9",
    },
    gradient: { chrome: ["#fbeee6", "#efe4f6"], accent: ["#f08a3c", "#e0457b"] },
    ansi: ["#3b3040", "#c62f45", "#23854a", "#a0700f", "#2a6fd1", "#8a45c9", "#16808a", "#f0e0da"],
  },
  sorbet: {
    label: "Sorbet",
    dark: false,
    ui: {
      bg: "#fcfbf8",
      "bg-sidebar": "#eef6f0",
      "bg-hover": "#e2eee6",
      "bg-active": "#d5e6da",
      "bg-raised": "#ffffff",
      border: "#dce6de",
      fg: "#24302b",
      "fg-dim": "#6a7a72",
      accent: "#e0526b",
      green: "#1f8a5b",
      red: "#c8324a",
      blue: "#2b6fc9",
      purple: "#8b4cc7",
    },
    gradient: { chrome: ["#e3f5ec", "#fde8da"], accent: ["#fb7185", "#f472b6"] },
    ansi: ["#2f3a35", "#c8324a", "#1f8a5b", "#9a6a00", "#2b6fc9", "#8b4cc7", "#157f86", "#e2eee6"],
  },
  lavender: {
    label: "Lavender",
    dark: false,
    ui: {
      bg: "#fbfaff",
      "bg-sidebar": "#efebfb",
      "bg-hover": "#e5dff7",
      "bg-active": "#d9d0f2",
      "bg-raised": "#ffffff",
      border: "#ddd6f0",
      fg: "#27233a",
      "fg-dim": "#6f6888",
      accent: "#7c4ddb",
      green: "#1f8455",
      red: "#c42f4f",
      blue: "#2f6fd6",
      purple: "#9a3fc4",
    },
    gradient: { chrome: ["#ebe4fb", "#e0eefc"], accent: ["#8b5cf6", "#3b82f6"] },
    ansi: ["#2f2a45", "#c42f4f", "#1f8455", "#946a00", "#2f6fd6", "#9a3fc4", "#13808c", "#e5dff7"],
  },
  seafoam: {
    label: "Seafoam",
    dark: false,
    ui: {
      bg: "#f8fcfc",
      "bg-sidebar": "#e8f5f4",
      "bg-hover": "#d9eeed",
      "bg-active": "#cae5e4",
      "bg-raised": "#ffffff",
      border: "#d3e5e5",
      fg: "#1e2f33",
      "fg-dim": "#637a7f",
      accent: "#0f8a80",
      green: "#1b7f4c",
      red: "#c0354a",
      blue: "#2563c7",
      purple: "#7d48c2",
    },
    gradient: { chrome: ["#dcf4f1", "#e0eafa"], accent: ["#14b8a6", "#3b82f6"] },
    ansi: ["#2a3a3e", "#c0354a", "#1b7f4c", "#93690a", "#2563c7", "#7d48c2", "#0f7f86", "#d9eeed"],
  },
  blossom: {
    label: "Blossom",
    dark: false,
    ui: {
      bg: "#fffafb",
      "bg-sidebar": "#fbecf1",
      "bg-hover": "#f5dee6",
      "bg-active": "#eed0db",
      "bg-raised": "#ffffff",
      border: "#efd9e1",
      fg: "#33222a",
      "fg-dim": "#806a73",
      accent: "#d63a64",
      green: "#23804f",
      red: "#c0283f",
      blue: "#2d6bcc",
      purple: "#a03cc0",
    },
    gradient: { chrome: ["#fde3ec", "#fdf1dc"], accent: ["#f43f5e", "#c026d3"] },
    ansi: ["#3a2a31", "#c0283f", "#23804f", "#9a6800", "#2d6bcc", "#a03cc0", "#147f8a", "#f5dee6"],
  },
  vaporwave: {
    label: "Vaporwave",
    dark: true,
    ui: {
      bg: "#1b1530",
      "bg-sidebar": "#231a40",
      "bg-hover": "#33285a",
      "bg-active": "#40336f",
      "bg-raised": "#231c3a",
      border: "#42356b",
      fg: "#efe9ff",
      "fg-dim": "#a79bcb",
      accent: "#ff71ce",
      green: "#3ee6a0",
      red: "#ff5c8a",
      blue: "#01cdfe",
      purple: "#b967ff",
    },
    gradient: { chrome: ["#3a1c6e", "#0f4a5c"], accent: ["#ff71ce", "#01cdfe"] },
    selection: "#4a3c7c",
    ansi: ["#2f2750", "#ff5c8a", "#3ee6a0", "#fffb96", "#01cdfe", "#b967ff", "#5ff2e8", "#e1d9f7"],
  },
  cyberpunk: {
    label: "Cyberpunk",
    dark: true,
    ui: {
      bg: "#12131c",
      "bg-sidebar": "#191a28",
      "bg-hover": "#262840",
      "bg-active": "#333655",
      "bg-raised": "#191b27",
      border: "#34365a",
      fg: "#eef0ff",
      "fg-dim": "#9a9dbf",
      accent: "#fcee0a",
      green: "#3be89a",
      red: "#ff3864",
      blue: "#2de2e6",
      purple: "#c264fe",
    },
    gradient: { chrome: ["#1a1c3c", "#3c0f3f"], accent: ["#fcee0a", "#ff3864"] },
    selection: "#3a3d63",
    ansi: ["#262838", "#ff3864", "#3be89a", "#fcee0a", "#2de2e6", "#c264fe", "#5ff2e8", "#dfe1f5"],
  },
  mango: {
    label: "Mango",
    dark: false,
    ui: {
      bg: "#fffaf0",
      "bg-sidebar": "#fdf0d8",
      "bg-hover": "#f6e3c2",
      "bg-active": "#efd4a8",
      "bg-raised": "#ffffff",
      border: "#e6d2ad",
      fg: "#3d2c1a",
      "fg-dim": "#806a4f",
      accent: "#e8590c",
      green: "#2b8a3e",
      red: "#d6336c",
      blue: "#1c7ed6",
      purple: "#9c36b5",
    },
    gradient: { chrome: ["#ffe9b0", "#ffd6dc"], accent: ["#ff9f1c", "#f0447a"] },
    ansi: ["#3d2c1a", "#c92a4b", "#2b8a3e", "#a86400", "#1c7ed6", "#9c36b5", "#0c8599", "#f3e4c8"],
  },
  bubblegum: {
    label: "Bubblegum",
    dark: false,
    ui: {
      bg: "#fff7fb",
      "bg-sidebar": "#fdeaf4",
      "bg-hover": "#f8dbea",
      "bg-active": "#f1c9de",
      "bg-raised": "#ffffff",
      border: "#ecc7da",
      fg: "#3f2535",
      "fg-dim": "#85647a",
      accent: "#e0408f",
      green: "#1f9d62",
      red: "#d6336c",
      blue: "#2f86d6",
      purple: "#9c4fd6",
    },
    gradient: { chrome: ["#ffd9ec", "#d6ecff"], accent: ["#ff6fb5", "#5ab0ff"] },
    ansi: ["#3f2535", "#c2255c", "#1f9d62", "#9a6800", "#2f86d6", "#9c4fd6", "#0c8599", "#f6dfeb"],
  },
  "lava-lamp": {
    label: "Lava Lamp",
    dark: true,
    ui: {
      bg: "#1f1420",
      "bg-sidebar": "#2b1526",
      "bg-hover": "#3d2136",
      "bg-active": "#4f2b45",
      "bg-raised": "#2a1a2b",
      border: "#4a2c44",
      fg: "#f6e9ee",
      "fg-dim": "#bb9fb0",
      accent: "#ff7a3d",
      green: "#5fd38d",
      red: "#ff5470",
      blue: "#6fb3ff",
      purple: "#d58cff",
    },
    gradient: {
      chrome: ["#3a1230", "#4a1a12"],
      accent: ["#ffb03a", "#ff3d81"],
      fx: {
        motion: "lava",
        back: "radial-gradient(17% 15% at 24% 58%, #ff5a1fcc, transparent 70%), radial-gradient(13% 12% at 74% 40%, #ff2d87cc, transparent 70%)",
        front: "radial-gradient(11% 13% at 30% 38%, #ffc233b3, transparent 70%), radial-gradient(10% 11% at 66% 62%, #b23cffb3, transparent 70%)",
      },
    },
    selection: "#5a3350",
    ansi: ["#38263a", "#ff5470", "#5fd38d", "#ffc24b", "#6fb3ff", "#d58cff", "#5fd1c9", "#ecdde4"],
  },
  "northern-lights": {
    label: "Northern Lights",
    dark: true,
    ui: {
      bg: "#0d1a1f",
      "bg-sidebar": "#0f2a2c",
      "bg-hover": "#18393b",
      "bg-active": "#214a4c",
      "bg-raised": "#122428",
      border: "#22403f",
      fg: "#e3f4ef",
      "fg-dim": "#8fb3ac",
      accent: "#6ef0b8",
      green: "#58e08f",
      red: "#ff7a85",
      blue: "#6ab8ff",
      purple: "#b79bff",
    },
    gradient: {
      chrome: ["#0a2e33", "#1a1846"],
      accent: ["#5cf2a8", "#7aa8ff"],
      fx: {
        motion: "curtain",
        back: "radial-gradient(30% 9% at 32% 42%, #3dffa2cc, transparent 70%), radial-gradient(26% 8% at 68% 58%, #6a5cffcc, transparent 70%)",
        front: "radial-gradient(24% 7% at 30% 60%, #21d9d0b3, transparent 70%), radial-gradient(20% 6% at 72% 38%, #c35cffb3, transparent 70%)",
      },
    },
    selection: "#26504f",
    ansi: ["#213539", "#ff7a85", "#58e08f", "#f5d76e", "#6ab8ff", "#b79bff", "#4fe3d3", "#d5e9e4"],
  },
  "blue-whale": {
    label: "Blue Whale",
    dark: true,
    ui: {
      bg: "#06182b",
      "bg-sidebar": "#08233d",
      "bg-hover": "#0f3354",
      "bg-active": "#164369",
      "bg-raised": "#0a2038",
      border: "#163a5c",
      fg: "#e3f1fb",
      "fg-dim": "#8db3cf",
      accent: "#38bdf8",
      green: "#4ade9f",
      red: "#ff7a8a",
      blue: "#60a5fa",
      purple: "#a5b4fc",
    },
    gradient: {
      chrome: ["#0b4a6e", "#07244a", "#16114a"],
      accent: ["#38bdf8", "#2dd4bf", "#818cf8"],
      fx: {
        motion: "whale",
        back: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><linearGradient id='g' x2='0' y2='1'><stop stop-color='%232c5a96'/><stop offset='.55' stop-color='%234f86c4'/><stop offset='1' stop-color='%2392c1ea'/></linearGradient><g id='w'><path fill='url(%23g)' d='M68 48C68 46 64 45.3 58 45.4C52 45.5 46 46 42 46.7l-1-1.3-.6 1.5L35 48.2l-4-2.2 1.6 2.7-1.6 2.7 4-2.2C48 50 58 51.6 66 50.2c1.5-.5 2-1.2 2-2.2z'/><path fill='none' stroke='%23cfe8fb' stroke-opacity='.35' stroke-width='.22' d='M53 50.9h9M54 50.4h10M55 49.9h10'/><circle cx='64' cy='48.1' r='.42' fill='%23061a2e'/></g></defs><use href='%23w' transform='matrix(.3 0 0 .3 10 50.6)'/><use href='%23w' transform='matrix(.17 0 0 .17 19 59.3)' opacity='.85'/></svg>\"), repeating-conic-gradient(from 150deg at 38% 18%, #0000 0 4deg, #9be7ff0c 5deg 7deg, #0000 8deg 12deg), radial-gradient(40% 9% at 50% 33%, #2dd4bf66, transparent 70%), radial-gradient(26% 12% at 64% 64%, #6366f177, transparent 70%), radial-gradient(20% 10% at 30% 58%, #0ea5e955, transparent 70%)",
        front: "radial-gradient(30% 41% at 30% 55%, #38bdf8a6, transparent 70%) 0 0 / 34% 25%, radial-gradient(12% 22% at 70% 30%, #2dd4bf99, transparent 70%) 6% 0 / 46% 25%, radial-gradient(5% 25% at 25% 50%, #a5b4fc66, transparent 70%) 0 3% / 62% 12.5%, radial-gradient(1.4% 1.4% at 50% 50%, #c7d2fe33, transparent 70%) 0 2vmax / 6% 12.5%",
      },
    },
    selection: "#1d4a73",
    ansi: ["#12304a", "#ff7a8a", "#4ade9f", "#f5cf6b", "#60a5fa", "#a5b4fc", "#2dd4bf", "#d3e6f5"],
  },
  disco: {
    label: "Disco",
    dark: true,
    ui: {
      bg: "#17131f",
      "bg-sidebar": "#201a2c",
      "bg-hover": "#31283f",
      "bg-active": "#40344f",
      "bg-raised": "#211b2c",
      border: "#43375a",
      fg: "#f4eefc",
      "fg-dim": "#a99cc0",
      accent: "#ff4fd8",
      green: "#3df58a",
      red: "#ff4d6d",
      blue: "#4dc9ff",
      purple: "#b96bff",
    },
    gradient: {
      chrome: ["#2a1650", "#101a4a"],
      accent: ["#ff4fd8", "#ffd23f", "#3df5c8"],
      fx: {
        motion: "spin",
        back: "conic-gradient(#ff3dc8b3, #ffd23fb3, #3df5c8b3, #4d7dffb3, #b24dffb3, #ff3dc8b3)",
        front: "repeating-conic-gradient(#ffffff26 0deg 5deg, transparent 5deg 30deg)",
      },
    },
    selection: "#4d3f66",
    ansi: ["#2c2538", "#ff4d6d", "#3df58a", "#ffd23f", "#4dc9ff", "#b96bff", "#3df5c8", "#e6def2"],
  },
  jellyfish: {
    label: "Jellyfish",
    dark: true,
    ui: {
      bg: "#0c1426",
      "bg-sidebar": "#101d3a",
      "bg-hover": "#1a2b52",
      "bg-active": "#233867",
      "bg-raised": "#111c33",
      border: "#243862",
      fg: "#e6eeff",
      "fg-dim": "#8fa3cf",
      accent: "#ff7ad9",
      green: "#4be3a4",
      red: "#ff6b81",
      blue: "#5cc8ff",
      purple: "#b18cff",
    },
    gradient: {
      chrome: ["#0b1f4a", "#2a1150"],
      accent: ["#5ce1ff", "#ff7ad9"],
      fx: {
        motion: "pulse",
        back: "radial-gradient(14% 17% at 26% 44%, #29b6ffcc, transparent 70%), radial-gradient(12% 15% at 72% 58%, #ff5ccdcc, transparent 70%)",
        front: "radial-gradient(9% 11% at 30% 62%, #8a6bffb3, transparent 70%), radial-gradient(8% 10% at 68% 38%, #3dffd0b3, transparent 70%)",
      },
    },
    selection: "#2b447a",
    ansi: ["#1e2a47", "#ff6b81", "#4be3a4", "#ffd866", "#5cc8ff", "#b18cff", "#4fe3e3", "#d8e2f7"],
  },
  synthwave: {
    label: "Synthwave",
    dark: true,
    ui: {
      bg: "#1a1028",
      "bg-sidebar": "#241338",
      "bg-hover": "#35204f",
      "bg-active": "#452a66",
      "bg-raised": "#22152f",
      border: "#472c68",
      fg: "#f7ecff",
      "fg-dim": "#b49ccc",
      accent: "#ff5fa2",
      green: "#3ff0b0",
      red: "#ff5370",
      blue: "#56ccff",
      purple: "#c084ff",
    },
    gradient: {
      chrome: ["#2c0f52", "#4a1040"],
      accent: ["#ff5fa2", "#ffb347"],
      fx: {
        motion: "drift",
        back: "radial-gradient(16% 18% at 28% 62%, #ff8a3dcc, transparent 70%), radial-gradient(20% 10% at 70% 36%, #ff2d95cc, transparent 70%)",
        front: "radial-gradient(14% 9% at 26% 38%, #29d3ffb3, transparent 70%), radial-gradient(12% 12% at 72% 60%, #8a4dffb3, transparent 70%)",
      },
    },
    selection: "#553680",
    ansi: ["#32234a", "#ff5370", "#3ff0b0", "#ffcb6b", "#56ccff", "#c084ff", "#5ff2e8", "#eadcf7"],
  },
  campfire: {
    label: "Campfire",
    dark: true,
    ui: {
      bg: "#1a1110",
      "bg-sidebar": "#24130f",
      "bg-hover": "#36201a",
      "bg-active": "#472a20",
      "bg-raised": "#21150f",
      border: "#4a2a1f",
      fg: "#f8ece4",
      "fg-dim": "#bfa293",
      accent: "#ff9f43",
      green: "#7bd88f",
      red: "#ff5e57",
      blue: "#74b9ff",
      purple: "#d6a2e8",
    },
    gradient: {
      chrome: ["#2e0f22", "#45170a", "#1c1030"],
      accent: ["#ffd166", "#ff8a3d", "#ff4d6d"],
      fx: {
        motion: "rise",
        back: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><path id='t' d='M0 0C-1.6 0-2.2-1.4-1.6-2.8-1.1-4 0-4.6.1-6.6.9-5.2 2-3.8 1.7-2.2 1.5-.9 1-0 0 0Z'/><linearGradient id='y' x2='0' y1='1' y2='0'><stop stop-color='%23fff1b8'/><stop offset='.35' stop-color='%23ffb347'/><stop offset='.75' stop-color='%23ff5a1f' stop-opacity='.7'/><stop offset='1' stop-color='%23ff3d6e' stop-opacity='0'/></linearGradient><filter id='w' x='-1' y='-1' width='3' height='3'><feGaussianBlur stdDeviation='.45'/></filter></defs><g fill='url(%23y)' filter='url(%23w)'><use href='%23t' transform='matrix(1.15 0 0 1.15 22.4 71)'/><use href='%23t' transform='matrix(-1.45 0 0 1.45 24.6 71)'/><use href='%23t' transform='matrix(1 0 0 1 26.6 71)'/><use href='%23t' transform='matrix(-.8 0 0 .8 23.6 71)'/><use href='%23t' transform='matrix(1.2 0 0 1.2 75.5 71)'/><use href='%23t' transform='matrix(-.9 0 0 .9 77.4 71)'/></g></svg>\"), radial-gradient(10% 9% at 24.5% 70%, #ffc233b3, transparent 70%), radial-gradient(16% 14% at 24% 72%, #ff5a1fcc, transparent 70%), radial-gradient(12% 10% at 76.5% 70%, #ff7b39b3, transparent 70%), radial-gradient(14% 10% at 33% 74%, #ff3d6e99, transparent 70%), radial-gradient(30% 12% at 50% 64%, #ff5a1fcc, transparent 70%), radial-gradient(18% 10% at 62% 58%, #ff3d6eaa, transparent 70%), radial-gradient(14% 12% at 25% 38%, #7c3aed40, transparent 70%), radial-gradient(30% 14% at 52% 36%, #7c3aed40, transparent 70%)",
        mid: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 133 100'><defs><filter id='b' x='-1' y='-1' width='3' height='3'><feGaussianBlur stdDeviation='.9'/></filter></defs><g filter='url(%23b)'><circle cx='80.88' cy='70.31' r='1.45' fill='%23ff7b39' fill-opacity='.94'/><circle cx='101.04' cy='87.17' r='1.4' fill='%23ff7b39' fill-opacity='.7'/><circle cx='11.39' cy='47.11' r='2.35' fill='%23ff7b39' fill-opacity='.66'/><circle cx='118.37' cy='62.51' r='2.36' fill='%23ff7b39' fill-opacity='.94'/><circle cx='113.41' cy='17.51' r='2.27' fill='%23ff5d8f' fill-opacity='.61'/><circle cx='62.88' cy='28.71' r='1.7' fill='%23ff7b39' fill-opacity='.69'/><circle cx='40.7' cy='84.97' r='1.6' fill='%23ffb347' fill-opacity='.81'/><circle cx='8.21' cy='81.2' r='2.05' fill='%23ffb347' fill-opacity='.71'/></g></svg>\") 0 0 / 33.3% 25%",
        front: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 50'><defs><radialGradient id='e'><stop stop-color='%23fff7d6'/><stop offset='.3' stop-color='%23ffd166'/><stop offset='1' stop-color='%23ff7b39' stop-opacity='0'/></radialGradient></defs><g fill='url(%23e)'><ellipse cx='79.94' cy='24.15' rx='.87' ry='1.71'/><ellipse cx='32.68' cy='24.17' rx='.76' ry='1.58'/><ellipse cx='69.24' cy='5.51' rx='.64' ry='1.55'/><ellipse cx='94.66' cy='4.01' rx='.94' ry='2.4'/><ellipse cx='73.48' cy='40.17' rx='.68' ry='1.45'/><ellipse cx='4.7' cy='37.66' rx='1.09' ry='1.93'/><ellipse cx='3.85' cy='5.06' rx='.8' ry='1.64'/><ellipse cx='20.01' cy='45.03' rx='.9' ry='2.23'/><ellipse cx='90.39' cy='44.45' rx='.83' ry='1.82'/><ellipse cx='52.32' cy='37.13' rx='.63' ry='2.32'/><ellipse cx='11.57' cy='17.99' rx='.62' ry='1.89'/><ellipse cx='34.96' cy='43.66' rx='1.02' ry='1.53'/></g></svg>\") 0 0 / 25% 12.5%",
      },
    },
    selection: "#5a3226",
    ansi: ["#3a2622", "#ff5e57", "#7bd88f", "#ffcb6b", "#74b9ff", "#d6a2e8", "#5fd1c9", "#eaddd5"],
  },
  "koi-pond": {
    label: "Koi Pond",
    dark: true,
    ui: {
      bg: "#0c1714",
      "bg-sidebar": "#0f211c",
      "bg-hover": "#183229",
      "bg-active": "#204136",
      "bg-raised": "#11201b",
      border: "#22403a",
      fg: "#e6f2ec",
      "fg-dim": "#93b3a6",
      accent: "#ff8c42",
      green: "#5fd38d",
      red: "#ff6b6b",
      blue: "#6cb8ff",
      purple: "#c3a6ff",
    },
    gradient: {
      chrome: ["#0b3a32", "#0d2a3e", "#1f1d45"],
      accent: ["#ff8c42", "#ff5d73", "#ffd6a5"],
      fx: {
        motion: "orbit",
        back: "radial-gradient(40% 30% at 50% 50%, #14b8a640, transparent 70%), radial-gradient(14% 14% at 26% 40%, #5eead433, transparent 70%), radial-gradient(12% 16% at 24% 64%, #a78bfa33, transparent 70%), radial-gradient(10% 10% at 74% 46%, #3fbf8a33, transparent 70%)",
        mid: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><g id='k'><path d='M4 0C4-1.1 2.2-1.5 0-1.4-1.8-1.3-3-.6-3.8-.25L-5.6-1.1-5.2 0-5.6 1.1-3.8.25C-3 .6-1.8 1.3 0 1.4 2.2 1.5 4 1.1 4 0Z'/><path d='M1.2-1.3.4-2.3-.6-1.3ZM1.2 1.3.4 2.3-.6 1.3Z' fill-opacity='.6'/></g><filter id='u' x='-.2' y='-.2' width='1.4' height='1.4'><feGaussianBlur stdDeviation='.24'/></filter></defs><g filter='url(%23u)' opacity='.72'><g transform='matrix(-0 -1 1 -0 23 50)'><use href='%23k' fill='%23ff7a2e'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23fff1e0'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23fff1e0'/></g><g transform='matrix(-.74 -.42 .42 -.74 35 75.98)'><use href='%23k' fill='%23fff1e0'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23ff4f6b'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23ff4f6b'/></g><g transform='matrix(.73 -.34 .34 .73 39.86 28.25)'><use href='%23k' fill='%23ffc14d'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23ff7a2e'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23ff7a2e'/></g><g transform='matrix(.82 .47 -.47 .82 64.5 24.89)'><use href='%23k' fill='%23ff4f6b'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23fff1e0'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23fff1e0'/></g><g transform='matrix(-.37 .65 -.65 -.37 71.65 62.5)'><use href='%23k' fill='%23fff1e0'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23ff7a2e'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23ff7a2e'/></g><g transform='matrix(.3 -.63 .63 .3 21.9 36.9)'><use href='%23k' fill='%23ffc14d'/><ellipse cx='1.4' cy='-.2' rx='1.3' ry='.75' fill='%23fff1e0'/><ellipse cx='-1.6' cy='.3' rx='.9' ry='.55' fill='%23fff1e0'/></g></g></svg>\")",
        front: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><path id='l' d='M0 0 2.56-.42A2.6 2.6 0 1 0 2.56.42Z'/></defs><g fill='%232f9e74' fill-opacity='.5' stroke='%2386efac' stroke-opacity='.35' stroke-width='.12'><use href='%23l' transform='matrix(.94 .34 -.34 .94 22 38)'/><use href='%23l' transform='matrix(-.54 .45 -.45 -.54 25.5 41)'/><use href='%23l' transform='matrix(-.21 -1.18 1.18 -.21 21 62)'/><use href='%23l' transform='matrix(.1 .54 -.54 .1 27 55)'/><use href='%23l' transform='matrix(-1.03 -.38 .38 -1.03 78 35)'/><use href='%23l' transform='matrix(.69 -.4 .4 .69 76 64)'/></g><g fill='%23f9a8d4'><ellipse cx='21.6' cy='60.6' rx='.42' ry='1.15' transform='rotate(-50 21.6 61.6)'/><ellipse cx='21.6' cy='60.6' rx='.42' ry='1.15' transform='rotate(-25 21.6 61.6)'/><ellipse cx='21.6' cy='60.6' rx='.42' ry='1.15' transform='rotate(0 21.6 61.6)'/><ellipse cx='21.6' cy='60.6' rx='.42' ry='1.15' transform='rotate(25 21.6 61.6)'/><ellipse cx='21.6' cy='60.6' rx='.42' ry='1.15' transform='rotate(50 21.6 61.6)'/></g><circle cx='21.6' cy='61.4' r='.35' fill='%23ffe08a'/></svg>\")",
      },
    },
    selection: "#2a4d42",
    ansi: ["#1f302b", "#ff6b6b", "#5fd38d", "#f5cf6b", "#6cb8ff", "#c3a6ff", "#5fd1c9", "#d5e6df"],
  },
  stardust: {
    label: "Stardust",
    dark: true,
    ui: {
      bg: "#0b0a18",
      "bg-sidebar": "#100e24",
      "bg-hover": "#1c1938",
      "bg-active": "#272247",
      "bg-raised": "#131129",
      border: "#2a2550",
      fg: "#ecebff",
      "fg-dim": "#9d99c9",
      accent: "#a78bfa",
      green: "#5eead4",
      red: "#fb7185",
      blue: "#7dd3fc",
      purple: "#c084fc",
    },
    gradient: {
      chrome: ["#1a0c42", "#0a1840", "#2e0b3e"],
      accent: ["#a78bfa", "#f0abfc", "#67e8f9"],
      fx: {
        motion: "twinkle",
        back: "radial-gradient(9% 6% at 23% 44%, #7c3aedb3, transparent 70%), radial-gradient(8% 7% at 76% 58%, #db2777a6, transparent 70%), radial-gradient(7% 5% at 31% 70%, #06b6d499, transparent 70%), radial-gradient(7% 6% at 70% 27%, #f59e0b66, transparent 70%), radial-gradient(6% 8% at 52% 76%, #c026d388, transparent 70%), radial-gradient(22% 12% at 38% 46%, #7c3aedaa, transparent 70%), radial-gradient(18% 14% at 64% 56%, #db277799, transparent 70%), radial-gradient(16% 9% at 56% 38%, #06b6d488, transparent 70%), radial-gradient(10% 8% at 30% 62%, #f59e0b55, transparent 70%)",
        mid: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><g fill='%23ffffff'><circle cx='32.74' cy='15.78' r='.45' fill-opacity='.98'/><circle cx='64.79' cy='8.1' r='.27' fill-opacity='.65'/><circle cx='53.52' cy='36.84' r='.35' fill-opacity='.82'/><circle cx='6.68' cy='50.73' r='.22' fill-opacity='.74'/><circle cx='7.85' cy='9.89' r='.37' fill-opacity='.98'/><circle cx='96.67' cy='5.57' r='.32' fill-opacity='.6'/><circle cx='31.23' cy='80.98' r='.26' fill-opacity='.7'/><circle cx='18.71' cy='58' r='.22' fill-opacity='.62'/><circle cx='63.61' cy='37.49' r='.31' fill-opacity='.56'/><circle cx='31.79' cy='58.39' r='.31' fill-opacity='.71'/><circle cx='45.41' cy='30.38' r='.44' fill-opacity='1'/><circle cx='52.47' cy='86.76' r='.31' fill-opacity='.67'/><circle cx='57.83' cy='45.71' r='.32' fill-opacity='.63'/><circle cx='47.46' cy='66.09' r='.28' fill-opacity='.92'/><circle cx='81.29' cy='85.67' r='.29' fill-opacity='.67'/></g><g fill='%23c7d2fe'><circle cx='42.6' cy='82.03' r='.35' fill-opacity='.83'/><circle cx='13.13' cy='22.88' r='.23' fill-opacity='.95'/><circle cx='85.13' cy='29.38' r='.24' fill-opacity='.58'/><circle cx='78.85' cy='69.5' r='.35' fill-opacity='.59'/><circle cx='4.84' cy='66.49' r='.23' fill-opacity='.79'/><circle cx='6.78' cy='76.29' r='.31' fill-opacity='.56'/><circle cx='28.29' cy='41.7' r='.47' fill-opacity='.75'/></g><g fill='%23f0abfc'><circle cx='62.49' cy='93.88' r='.45' fill-opacity='.91'/><circle cx='72.49' cy='29.22' r='.26' fill-opacity='.56'/><circle cx='83.32' cy='93.58' r='.36' fill-opacity='.9'/><circle cx='17.47' cy='12.48' r='.41' fill-opacity='.65'/></g><g fill='%23a5f3fc'><circle cx='54.68' cy='7.15' r='.38' fill-opacity='.62'/><circle cx='15.89' cy='48.92' r='.36' fill-opacity='.62'/><circle cx='75.93' cy='57.16' r='.44' fill-opacity='.86'/><circle cx='38.81' cy='66.53' r='.44' fill-opacity='.91'/></g></svg>\") 0 0 / 25% 25%",
        front: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><path id='s' d='M0-3.2L.22 0 0 3.2-.22 0ZM-2 0 0 .16 2 0 0-.16Z'/><radialGradient id='g'><stop stop-color='%23fff'/><stop offset='.25' stop-color='%23fff' stop-opacity='.5'/><stop offset='1' stop-color='%23fff' stop-opacity='0'/></radialGradient></defs><circle cx='89.33' cy='93.92' r='2.29' fill='url(%23g)' opacity='.55'/><use href='%23s' fill='%23ffffff' transform='matrix(.88 0 0 .88 89.33 93.92)'/><circle cx='90.95' cy='37.82' r='2.56' fill='url(%23g)' opacity='.55'/><use href='%23s' fill='%23fde68a' transform='matrix(.99 0 0 .99 90.95 37.82)'/><circle cx='24.84' cy='25.42' r='2.61' fill='url(%23g)' opacity='.55'/><use href='%23s' fill='%23f0abfc' transform='matrix(1.01 0 0 1.01 24.84 25.42)'/><circle cx='61.17' cy='86.03' r='2.94' fill='url(%23g)' opacity='.55'/><use href='%23s' fill='%23c7d2fe' transform='matrix(1.13 0 0 1.13 61.17 86.03)'/><circle cx='12.63' cy='64.45' r='1.97' fill='url(%23g)' opacity='.55'/><use href='%23s' fill='%23a5f3fc' transform='matrix(.76 0 0 .76 12.63 64.45)'/><circle cx='34.93' cy='77.07' r='.45' fill='%23ffffff'/><circle cx='70.23' cy='20.3' r='.38' fill='%23fde68a'/><circle cx='93.23' cy='64.15' r='.38' fill='%23f0abfc'/><circle cx='36.54' cy='54.38' r='.5' fill='%23c7d2fe'/><circle cx='52.12' cy='6.68' r='.44' fill='%23a5f3fc'/><circle cx='70.27' cy='55.08' r='.45' fill='%23ffffff'/></svg>\") 0 0 / 50% 50%",
      },
    },
    selection: "#352e63",
    ansi: ["#1f1c38", "#fb7185", "#5eead4", "#fde68a", "#7dd3fc", "#c084fc", "#67e8f9", "#dcdaf5"],
  },
  mirage: {
    label: "Mirage",
    dark: true,
    ui: {
      bg: "#1c140c",
      "bg-sidebar": "#271a0e",
      "bg-hover": "#392614",
      "bg-active": "#4a321a",
      "bg-raised": "#22180e",
      border: "#4d351c",
      fg: "#f7ecdc",
      "fg-dim": "#c2a682",
      accent: "#f4a640",
      green: "#9ccc65",
      red: "#ef6f5e",
      blue: "#7fb8e0",
      purple: "#d0a0d8",
    },
    gradient: {
      chrome: ["#3d1f0c", "#4d2118", "#2c1a40"],
      accent: ["#ffcf70", "#ff9a62", "#e86a8a"],
      fx: {
        motion: "shimmer",
        back: "radial-gradient(4.5% 4.5% at 24% 47%, #ffd27ae6, transparent 70%), radial-gradient(11% 9% at 24% 48%, #ff9f4366, transparent 70%), radial-gradient(40% 6% at 40% 57%, #ff8a5c99, transparent 70%), radial-gradient(34% 8% at 34% 36%, #b45cd677, transparent 70%), radial-gradient(24% 6% at 28% 68%, #e8735acc, transparent 70%), radial-gradient(22% 5% at 66% 66%, #c0544acc, transparent 70%), radial-gradient(13% 13% at 62% 42%, #ffc14dd9, transparent 70%), radial-gradient(30% 10% at 46% 34%, #b45cd666, transparent 70%)",
        mid: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 50'><defs><filter id='h' x='0' y='-1' width='1' height='3'><feGaussianBlur stdDeviation='2.4'/></filter></defs><g fill='none' stroke='%23ffe1a8' stroke-opacity='.14' filter='url(%23h)'><path d='M0 14L12.5 15.56L25 16.2L37.5 15.56L50 14L62.5 12.44L75 11.8L87.5 12.44L100 14' stroke-width='5'/><path d='M0 35.8L12.5 35.24L25 33.95L37.5 32.69L50 32.2L62.5 32.76L75 34.05L87.5 35.31L100 35.8' stroke-width='3.5'/></g></svg>\") 0 55% / 25% 12.5% repeat-x",
        front: "radial-gradient(3.5% 1.6% at 24% 61%, #ffd27a99, transparent 70%), radial-gradient(7% 1.2% at 24.5% 63%, #ffe1a866, transparent 70%), radial-gradient(40% 5% at 50% 60%, #ffd9a040, transparent 70%), radial-gradient(14% 2.5% at 64% 58%, #ffc14d30, transparent 70%)",
      },
    },
    selection: "#5c4022",
    ansi: ["#3a2c1e", "#ef6f5e", "#9ccc65", "#ffcf70", "#7fb8e0", "#d0a0d8", "#6fd6c8", "#ede0cc"],
  },
  sakura: {
    label: "Sakura",
    dark: false,
    ui: {
      bg: "#fff8f9",
      "bg-sidebar": "#fbeef1",
      "bg-hover": "#f5dfe5",
      "bg-active": "#efd0d9",
      "bg-raised": "#ffffff",
      border: "#ecd3da",
      fg: "#3d2a30",
      "fg-dim": "#86666f",
      accent: "#e0527e",
      green: "#2f9e62",
      red: "#d6336c",
      blue: "#3b7fe0",
      purple: "#9b59b6",
    },
    gradient: {
      chrome: ["#fde2ea", "#fdf0e2", "#e8e6fb"],
      accent: ["#ff8fab", "#f6bd60", "#b8a1ff"],
      fx: {
        motion: "petals",
        back: "radial-gradient(20% 18% at 30% 40%, #ffb3c6b3, transparent 70%), radial-gradient(18% 16% at 70% 60%, #c9b8ffa6, transparent 70%), radial-gradient(14% 12% at 56% 34%, #ffd6a5a6, transparent 70%)",
        mid: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><defs><path id='p' d='M0-2.6C1.5-2.4 2-.6 1.2 1 .8 1.8.3 2.4 0 2.6-.3 2.4-.8 1.8-1.2 1-2-.6-1.5-2.4 0-2.6Z'/><filter id='b'><feGaussianBlur stdDeviation='.5'/></filter></defs><g filter='url(%23b)' opacity='.7'><use href='%23p' fill='%23f9a8c0' transform='matrix(1.25 -.03 .04 1.3 45.71 55.38)'/><use href='%23p' fill='%23ffb7c8' transform='matrix(.04 -.81 .93 .05 88.18 46.91)'/><use href='%23p' fill='%23ffd1dc' transform='matrix(.07 -.71 .83 .09 21.62 51.07)'/><use href='%23p' fill='%23ffb7c8' transform='matrix(.92 -.25 .26 .96 61.69 76.37)'/><use href='%23p' fill='%23ffd1dc' transform='matrix(.62 -.31 .4 .81 13.16 77.87)'/><use href='%23p' fill='%23f9a8c0' transform='matrix(-.79 .6 -.78 -1.03 67.41 8.77)'/><use href='%23p' fill='%23ffd1dc' transform='matrix(-.34 -.67 .8 -.41 93.4 91.83)'/><use href='%23p' fill='%23ffb7c8' transform='matrix(.88 -.2 .22 .94 19.17 6.35)'/><use href='%23p' fill='%23ffd1dc' transform='matrix(-.17 -.63 .84 -.23 46.16 30.03)'/></g></svg>\") 0 0 / 25% 25%",
        front: "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 150 100'><defs><path id='p' d='M0-2.6C1.5-2.4 2-.6 1.2 1 .8 1.8.3 2.4 0 2.6-.3 2.4-.8 1.8-1.2 1-2-.6-1.5-2.4 0-2.6Z'/><linearGradient id='q' x2='0' y2='1'><stop stop-color='%23fff5f8'/><stop offset='1' stop-color='%23ff8fab'/></linearGradient></defs><use href='%23p' fill='%23ffa8bf' transform='matrix(-1.07 1.15 -1.29 -1.19 115.39 22.28)'/><use href='%23p' fill='url(%23q)' transform='matrix(.94 1.11 -1.29 1.09 83.06 45.48)'/><use href='%23p' fill='%23ffa8bf' transform='matrix(-.71 -1.83 2.04 -.79 32.93 69.94)'/><use href='%23p' fill='url(%23q)' transform='matrix(1.64 -.85 .98 1.89 35.95 30.2)'/><use href='%23p' fill='%23ff8fab' transform='matrix(1.64 -.39 .52 2.17 139.05 76.09)'/><use href='%23p' fill='%23ff8fab' transform='matrix(-.21 -1.68 2.02 -.25 85.14 81.52)'/><use href='%23p' fill='%23ffa8bf' transform='matrix(-1.49 -.44 .48 -1.6 67.62 12.2)'/></svg>\") 0 0 / 37.5% 25%",
      },
    },
    ansi: ["#3d2a30", "#c2255c", "#2f9e62", "#9a6800", "#3b7fe0", "#9b59b6", "#0c8599", "#f3e3e8"],
  },
  unicorn: {
    label: "Unicorn",
    dark: false,
    ui: {
      bg: "#fdf7fd",
      "bg-sidebar": "#f6ecfa",
      "bg-hover": "#ecdef4",
      "bg-active": "#e0cdec",
      "bg-raised": "#ffffff",
      border: "#dcc9e6",
      fg: "#3a2a48",
      "fg-dim": "#7d6a8f",
      accent: "#d946b8",
      green: "#1f9d62",
      red: "#d6336c",
      blue: "#3b7fe0",
      purple: "#8b4fd9",
    },
    gradient: {
      chrome: ["#fbe0f1", "#dff0fd"],
      accent: ["#ff7ac8", "#a57bff", "#4fc3f7"],
      fx: {
        motion: "drift",
        back: "radial-gradient(17% 18% at 26% 40%, #ff8fd0e6, transparent 70%), radial-gradient(15% 16% at 72% 60%, #8fd3ffe6, transparent 70%)",
        front: "radial-gradient(12% 13% at 30% 62%, #ffe98fe6, transparent 70%), radial-gradient(11% 13% at 68% 38%, #c09bffe6, transparent 70%)",
      },
    },
    ansi: ["#3a2a48", "#c2255c", "#1f9d62", "#9a6800", "#3b7fe0", "#8b4fd9", "#0c8599", "#efe2f5"],
  },
  "high-contrast-light": {
    label: "High Contrast Light",
    dark: false,
    ui: {
      bg: "#ffffff",
      "bg-sidebar": "#f5f5f5",
      "bg-hover": "#e6e6e6",
      "bg-active": "#d6d6d6",
      "bg-raised": "#ffffff",
      border: "#6e6e6e",
      fg: "#000000",
      "fg-dim": "#3d3d3d",
      accent: "#0047b3",
      green: "#006b2e",
      red: "#b00020",
      blue: "#0047b3",
      purple: "#6a1b9a",
    },
    ansi: ["#000000", "#b00020", "#006b2e", "#7a5600", "#0047b3", "#6a1b9a", "#00616b", "#5a5a5a"],
  },
};

/// The theme picker's groups: Dark, Light, Gradient, then Animated (dark ones
/// first in the last two). Each alphabetical, the two clash themes pinned to
/// the top of theirs.
function themeGroups(themes) {
  const rank = (id) => (id.startsWith("clash-") ? 0 : 1);
  const ids = Object.keys(themes).sort(
    (a, b) =>
      Number(!!themes[b].dark) - Number(!!themes[a].dark) ||
      rank(a) - rank(b) ||
      themes[a].label.localeCompare(themes[b].label)
  );
  const fx = (id) => !!(themes[id].gradient && themes[id].gradient.fx);
  return [
    { label: "Dark", ids: ids.filter((id) => themes[id].dark && !themes[id].gradient) },
    { label: "Light", ids: ids.filter((id) => !themes[id].dark && !themes[id].gradient) },
    { label: "Gradient", ids: ids.filter((id) => themes[id].gradient && !fx(id)) },
    { label: "Animated", ids: ids.filter(fx) },
  ];
}

/// The gradient custom properties of a theme. A theme without `gradient`
/// gets its flat colours, so the rules that read them look exactly as before.
function themeGradients(t) {
  const u = t.ui;
  const g = t.gradient;
  if (!g) {
    return {
      "grad-chrome": u["bg-sidebar"],
      "grad-topbar": u["bg-sidebar"],
      "grad-rail": u.bg,
      "grad-accent": u.accent,
      "grad-select": u["bg-active"],
      "grad-tab": u.bg,
    };
  }
  // Any number of stops; an animated theme's chrome lets its backdrop through.
  const stops = (list, alpha = "") => list.map((c) => `${c}${alpha}`).join(", ");
  const glass = g.fx ? "8c" : "";
  const [a1, a2] = [g.accent[0], g.accent[g.accent.length - 1]];
  return {
    "grad-chrome": `linear-gradient(180deg, ${stops(g.chrome, glass)})`,
    "grad-topbar": `linear-gradient(90deg, ${stops(g.chrome, glass)})`,
    "grad-rail": `linear-gradient(0deg, ${stops(g.chrome, glass)})`,
    "grad-accent": `linear-gradient(135deg, ${stops(g.accent)})`,
    "grad-select": `linear-gradient(90deg, ${a1}40 0%, ${a2}14 100%)`,
    "grad-tab": `linear-gradient(${u.bg}, ${u.bg}) top / 100% calc(100% - 2px) no-repeat, linear-gradient(90deg, ${stops(g.accent)})`,
  };
}

/// How an animated theme's two backdrop layers move: one `animation` value
/// each, over the keyframes of style.css (transform only).
const FX_MOTIONS = {
  lava: ["fx-float 9s ease-in-out infinite alternate", "fx-float 13s ease-in-out infinite alternate-reverse"],
  curtain: ["fx-sway 8s ease-in-out infinite alternate", "fx-sway 11s ease-in-out infinite alternate-reverse"],
  spin: ["fx-spin 24s linear infinite", "fx-spin 16s linear infinite reverse"],
  pulse: ["fx-breathe 4.5s ease-in-out infinite alternate", "fx-float 10s ease-in-out infinite alternate-reverse"],
  drift: ["fx-float 14s ease-in-out infinite alternate", "fx-sway 11s ease-in-out infinite alternate-reverse"],
  // fx-fall and fx-flutter move 25% of the layer: a tile 25% or 12.5% tall loops seamlessly.
  whale: ["fx-glide 16s ease-in-out infinite alternate", "fx-flutter 14s linear infinite reverse"],
  // [back, front, mid]; a comma list runs several motions at once, one property each.
  rise: ["fx-flicker 2.3s ease-in-out infinite", "fx-flutter 6.5s linear infinite reverse, fx-twinkle 1.7s ease-in-out infinite", "fx-flutter 13s linear infinite reverse"],
  orbit: ["fx-drift 21s ease-in-out infinite alternate", "fx-drift 17s ease-in-out infinite alternate-reverse", "fx-spin 80s linear infinite, fx-rock 5s ease-in-out infinite alternate"],
  twinkle: ["fx-spin 300s linear infinite, fx-zoom 26s ease-in-out infinite alternate", "fx-spin 200s linear infinite, fx-twinkle 3.7s ease-in-out infinite", "fx-spin 420s linear infinite, fx-twinkle 5.9s ease-in-out infinite reverse"],
  shimmer: ["fx-drift 24s ease-in-out infinite alternate, fx-zoom 13s ease-in-out infinite alternate", "fx-shimmer 2.8s ease-in-out infinite alternate-reverse", "fx-slide 18s linear infinite, fx-bob 3.1s ease-in-out infinite alternate"],
  petals: ["fx-drift 20s ease-in-out infinite alternate", "fx-flutter 13s linear infinite, fx-rock 4.5s ease-in-out infinite alternate", "fx-flutter 24s linear infinite"],
};

/// The backdrop custom properties of a theme: its layers (`mid` is optional)
/// and their motions for an animated one (`gradient.fx`), `none` for every other. Each
/// value stays under the phone page's `LOOK_VAR_MAX` (`lookVars`).
function themeFx(t) {
  const fx = t.gradient && t.gradient.fx;
  const [a, b, m] = (fx && FX_MOTIONS[fx.motion]) || ["none", "none"];
  return {
    "fx-back": fx ? fx.back : "none",
    "fx-mid": (fx && fx.mid) || "none",
    "fx-front": fx ? fx.front : "none",
    "fx-motion-a": a,
    "fx-motion-m": (fx && fx.mid && m) || "none",
    "fx-motion-b": b,
  };
}

/// The theme in force: the fixed `theme`, or while `themeFollow` is on the
/// dark or light pick for the system's appearance. Unknown ids fall back.
function themeFor(s, systemDark) {
  if (!s.themeFollow) return THEMES[s.theme] ? s.theme : "clash-dark";
  const id = systemDark ? s.themeDark : s.themeLight;
  return THEMES[id] ? id : systemDark ? "clash-dark" : "clash-light";
}

/// The system's light/dark, as the webview reports it.
const SYSTEM_DARK = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;

function currentTheme() {
  return themeFor(state.settings, !SYSTEM_DARK || SYSTEM_DARK.matches);
}

/// Repaint in the theme in force. Terminal colours change under the WebGL
/// renderer's texture atlas, so its cached glyphs go too.
function paintTheme() {
  applyTheme(currentTheme());
  for (const entry of state.open.values()) {
    if (entry.term) entry.term.clearTextureAtlas?.();
  }
}
if (SYSTEM_DARK) SYSTEM_DARK.addEventListener("change", () => state.settings.themeFollow && paintTheme());

/// The page's backdrop layers and their tempo (backdrop.js), made on first use.
let themeBackdrop = null;

/// Set the backdrop's tempo from the sessions: living only in an animated
/// theme with `backdropLive` on; plain tempo otherwise.
function syncBackdrop() {
  if (!themeBackdrop) themeBackdrop = Backdrop.create(document);
  const t = THEMES[currentTheme()];
  const live = !!(t.gradient && t.gradient.fx) && state.settings.backdropLive !== false;
  themeBackdrop.update(live ? Backdrop.backdropMood(state.sessions) : null);
  themeBackdrop.refresh();
}

/// Mix `hex` toward white (amount > 0) or black (amount < 0) by that fraction.
/// Used for the bright ANSI slots and hover tints — a straight linear mix, which
/// is enough for palette variants and needs no colour-space machinery.
function mixColor(hex, amount) {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return hex;
  const n = parseInt(m[1], 16);
  const target = amount > 0 ? 255 : 0;
  const t = Math.abs(amount);
  const ch = (shift) => {
    const v = (n >> shift) & 0xff;
    return Math.round(v + (target - v) * t);
  };
  return `#${[ch(16), ch(8), ch(0)].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

/// Perceived brightness (sRGB luma, 0-1) — decides whether text on top of a
/// colour should be near-black or near-white.
function luma(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return 0;
  const n = parseInt(m[1], 16);
  return (0.2126 * ((n >> 16) & 0xff) + 0.7152 * ((n >> 8) & 0xff) + 0.0722 * (n & 0xff)) / 255;
}

/// The xterm palette currently in force. Reassigned by applyTheme and read when
/// a terminal is constructed, so new panes match the theme already on screen.
let TERM_THEME = {
  background: "#141414",
  foreground: "#d4d4d8",
  cursor: "#e8a33d",
  selectionBackground: "#3a3a40",
};

/// Paint a theme: CSS custom properties for the chrome, `TERM_THEME` (plus a
/// live update of every open terminal) for the panes. Unknown id → the default.
function applyTheme(id) {
  const t = THEMES[id] || THEMES["clash-dark"];
  const u = t.ui;
  const root = document.documentElement;
  for (const [key, value] of Object.entries(u)) root.style.setProperty(`--${key}`, value);
  // Derived: code/menu surface, text on filled accent, and the status palette
  // (unless the theme spelled it out, as clash dark does).
  root.style.setProperty("--bg-3", u["bg-raised"]);
  root.style.setProperty("--on-accent", luma(u.accent) > 0.55 ? "#14161a" : "#ffffff");
  const derived = {
    "st-running": u.green,
    "st-thinking": u.blue,
    // Waiting is yellow, as in the TUI: the theme's own ANSI yellow, so a blue
    // accent doesn't make it read as thinking.
    "st-waiting": t.ansi ? t.ansi[3] : u.accent,
    "st-starting": u.purple,
    "st-prompting": u.red,
    "st-idle": u["fg-dim"],
    "st-error": u.red,
  };
  for (const [key, value] of Object.entries(derived)) {
    if (!u[key]) root.style.setProperty(`--${key}`, value);
  }
  for (const [key, value] of Object.entries({ ...themeGradients(t), ...themeFx(t) })) root.style.setProperty(`--${key}`, value);
  syncBackdrop();
  // A few rules can't be expressed as a colour (icon filters, image blending).
  root.classList.toggle("theme-light", !t.dark);

  TERM_THEME = {
    background: u.bg,
    foreground: u.fg,
    cursor: u.accent,
    cursorAccent: u.bg,
    selectionBackground: t.selection || mixColor(u.bg, t.dark ? 0.16 : -0.12),
  };
  if (t.ansi) {
    const names = ["Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White"];
    t.ansi.forEach((color, i) => {
      TERM_THEME[names[i].toLowerCase()] = color;
      // Bright slots: lighten on dark themes, deepen on light ones, so bold
      // text stays legible instead of washing into the background.
      TERM_THEME[`bright${names[i]}`] = mixColor(color, t.dark ? 0.22 : -0.18);
    });
  }
  for (const entry of state.open.values()) {
    if (entry.term) entry.term.options.theme = TERM_THEME;
  }
  pushRemoteAppearance();
}

/// Hand the phone page this window's look — the theme's colours exactly as
/// applyTheme set them, the terminal palette and font — so it always matches
/// (docs/remote.md → *Same look as the desktop*). Cheap; stored, not sent.
function pushRemoteAppearance() {
  const root = document.documentElement;
  const vars = {};
  for (const name of root.style) if (name.startsWith("--")) vars[name] = root.style.getPropertyValue(name).trim();
  const s = state.settings;
  invoke("set_remote_appearance", {
    appearance: {
      theme: currentTheme(),
      light: root.classList.contains("theme-light"),
      backdropLive: s.backdropLive !== false,
      vars,
      terminal: {
        theme: TERM_THEME,
        fontFamily: s.fontFamily,
        fontSize: s.fontSize,
        fontWeight: s.fontWeight,
        lineHeight: s.lineHeight,
        letterSpacing: s.letterSpacing,
      },
    },
  }).catch(() => {});
}

/// Take over a wild claude in one step: confirm, kill the outside
/// process, resume its (dynamically associated, latest) conversation
/// under our daemon, then open the terminal — same flow as the TUI's
/// `a` on a wild row.
async function adoptWild(s) {
  const guard = await teamGuard(s, "takeover");
  if (guard === false) return;
  if (
    guard === null &&
    !(await uiConfirm(
      `Take over "${displayName(s)}"? The outside claude (PID ${s.wild_pid}) is killed and its conversation resumes here.`,
      "Take over"
    ))
  )
    return;
  try {
    await invoke("takeover_wild", {
      sessionId: s.id,
      pid: s.wild_pid,
      cwd: s.cwd || s.project_path || "",
      cols: 120,
      rows: 40,
    });
  } catch (e) {
    uiAlert(`Take over failed: ${e}`);
    refreshSessions();
    return;
  }
  refreshSessions();
  openSession(s.id);
}

/// Attach xterm's WebGL renderer, reacquiring it when the GL context is lost.
///
/// A lost context (WKWebView backgrounding, GPU pressure, the ~16-context cap
/// with many panes) used to silently drop the terminal to the DOM renderer —
/// whose stale/half-refreshed glyphs are exactly the "statusline redraws
/// badly" symptom — with nothing in clash.log to say it happened. Losses are
/// routinely transient, so try to get the context back a couple of times;
/// only then settle for the DOM renderer, and say so in the log either way.
function attachWebgl(entry, label, attempt = 0) {
  if (!window.WebglAddon || entry.webgl || entry.webglGaveUp) return;
  const term = entry.term;
  try {
    const webgl = new WebglAddon.WebglAddon();
    webgl.onContextLoss(() => {
      if (entry.webgl === webgl) entry.webgl = null;
      webgl.dispose();
      if (attempt < 2) {
        dlog(`webgl context lost on "${label}" — reacquiring (attempt ${attempt + 1})`);
        setTimeout(() => {
          // The terminal may have been closed or moved off screen while we
          // waited; syncTerminalRenderers attaches it when it is shown again.
          if (term.element && term.element.isConnected) attachWebgl(entry, label, attempt + 1);
        }, 1500);
      } else {
        entry.webglGaveUp = true;
        dlog(
          `webgl context lost on "${label}" ${attempt + 1}× — staying on the DOM renderer ` +
            `(rapid redraws like statuslines will look rougher until this terminal reopens)`
        );
      }
    });
    term.loadAddon(webgl);
    entry.webgl = webgl;
  } catch (e) {
    dlog(`webgl unavailable on "${label}": ${e} — DOM renderer in use`);
  }
}

/// Give an off-screen terminal's GPU memory back. Each WebGL renderer holds
/// Retina-sized drawing buffers for its pane plus glyph-atlas textures, and
/// every open tab of every workspace kept one alive — the bulk of the web
/// view's footprint. The addon's dispose never calls `loseContext`, so the
/// context (and its buffers) would otherwise wait for a GC; lose it
/// explicitly, after dispose has removed the addon's own context-loss handler.
function releaseWebgl(entry) {
  const webgl = entry.webgl;
  if (!webgl) return;
  entry.webgl = null;
  const canvases = entry.term.element ? [...entry.term.element.querySelectorAll("canvas")] : [];
  webgl.dispose();
  for (const c of canvases) {
    try {
      c.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
    } catch {
      /* not a WebGL canvas */
    }
  }
}

/// WebGL only for terminals on screen: attach when a terminal's element is
/// mounted in a pane, release it when it is not (another tab, another
/// workspace, a zoomed-away pane). Runs after every layout pass (`fitAll`).
/// A hidden terminal keeps its buffer and keeps receiving output; xterm pauses
/// its rendering while the element is not visible.
function syncTerminalRenderers() {
  for (const [sid, entry] of state.open) {
    if (!entry.term) continue;
    if (entry.el.isConnected) attachWebgl(entry, entry.name || sid);
    else releaseWebgl(entry);
  }
}

async function openSession(sid, label, opts = {}) {
  // Sessions are workspace-scoped: owned elsewhere → switch there first;
  // unowned → `opts.home` (the workspace a launch was clicked in) claims it,
  // else the active workspace.
  claimKeeperSessions(state.sessions.filter((s) => s.id === sid));
  const owner = sessionWorkspace(sid);
  const home = opts.home ? state.workspaces.indexOf(opts.home) : -1;
  if (owner === -1 && home >= 0 && home !== state.activeWs) {
    // The user left that workspace while the launch ran: the session goes
    // there without pulling them back, and opens on their next visit.
    moveTabToWorkspace(state.workspaces, sid, home, { place: true });
    pendingOpens.set(sid, label);
    saveWorkspaces();
    renderSidebar();
    flashToast(`${label || "Session"} started in workspace "${opts.home.name}"`);
    return;
  }
  if (owner >= 0 && owner !== state.activeWs) switchWorkspace(owner);
  claimSession(sid, home >= 0 ? home : state.activeWs);

  // `defer`: restore a stashed session as a placeholder tab (no process)
  // that resumes on first focus — see resumeDeferred / focusTerm.
  const defer = !!opts.defer;

  if (state.open.has(sid)) {
    assignToFocusedPane(sid); // focusing a deferred tab resumes it
    return;
  }

  const el = document.createElement("div");
  el.className = "term-wrap";

  const term = new Terminal({
    fontFamily: state.settings.fontFamily,
    fontSize: state.settings.fontSize,
    fontWeight: state.settings.fontWeight,
    fontWeightBold: state.settings.fontWeightBold,
    lineHeight: state.settings.lineHeight,
    letterSpacing: state.settings.letterSpacing,
    theme: TERM_THEME,
    scrollback: state.settings.scrollback,
    cursorStyle: state.settings.cursorStyle,
    cursorInactiveStyle: state.settings.cursorInactiveStyle,
    cursorWidth: state.settings.cursorWidth,
    cursorBlink: state.settings.cursorBlink,
    minimumContrastRatio: state.settings.minimumContrast,
    drawBoldTextInBrightColors: state.settings.brightBold,
    scrollSensitivity: state.settings.scrollSpeed,
    smoothScrollDuration: state.settings.smoothScroll,
    macOptionIsMeta: state.settings.optionMeta,
    // Claude Code turns on mouse tracking, so plain mouse drags are reported to
    // it as mouse events and never produce a text selection — making ⌘C / copy
    // impossible (and any stray partial selection copies garbled text). Match
    // the native macOS terminal convention (iTerm2 / Terminal.app): hold ⌥ while
    // dragging to force a real text selection that ⌘C and copy-on-select grab.
    // (On non-mac, xterm already lets Shift+drag force selection.) This is
    // mouse-only and independent of macOptionIsMeta, so it never affects typing
    // ⌥-composed glyphs (brackets/braces on AZERTY, etc.).
    macOptionClickForcesSelection: true,
    // Right-click selects the word under the pointer (parity with double-click),
    // a quick native affordance for grabbing a token to copy. Off for anyone who
    // wants right-click to stay out of the selection.
    rightClickSelectsWord: state.settings.rightClickWord,
    // OSC 8 hyperlinks (Claude Code emits these) — routed through openLink,
    // which asks / embeds / opens externally per the "Open links" setting.
    linkHandler: {
      activate: (_e, uri) => openLink(uri),
    },
  });
  // International layouts (e.g. AZERTY) type brackets/braces with Option
  // (⌥( = {, ⌥⇧( = [ …). macOptionIsMeta would turn those into ESC
  // sequences, making the characters impossible to type. Bypassing xterm
  // isn't enough either: WKWebView fires no keypress for Option combos,
  // and xterm's input-event fallback drops any insertText preceded by a
  // keydown (`!e.composed || !this._keyDownSeen`), so the glyph would be
  // silently swallowed. Send the composed character to the PTY directly.
  // With optionMeta on, Alt+letter stays Meta for readline word jumps
  // (⌥B/⌥F); with it off, ⌥ always composes — letters included.
  term.attachCustomKeyEventHandler((e) => {
    // Copy / paste. WKWebView has no native edit menu and xterm's canvas
    // selection isn't a DOM selection, so ⌘C/⌘V (macOS) and Ctrl+Shift+C/V
    // (Linux) never reach the clipboard on their own — handle them here via
    // the backend clipboard. Plain Ctrl+C (no Shift/Meta) is deliberately
    // left for xterm to forward to the PTY as SIGINT.
    const clipMod = e.metaKey || (e.ctrlKey && e.shiftKey);
    if (e.type === "keydown" && clipMod && (e.key === "c" || e.key === "C")) {
      // Only intercept when there's a selection to copy; otherwise let the
      // keystroke through (e.g. bare ⌘C with no selection is a no-op).
      if (term.hasSelection()) {
        const sel = term.getSelection();
        if (sel) invoke("clipboard_write_text", { text: sel }).catch(console.error);
        e.preventDefault();
        return false;
      }
    }
    if (e.type === "keydown" && clipMod && (e.key === "v" || e.key === "V")) {
      // term.paste() respects bracketed-paste mode, so multi-line pastes
      // don't auto-execute in the shell / Claude's input.
      invoke("clipboard_read_text")
        .then((text) => {
          if (text) term.paste(text);
        })
        .catch(console.error);
      e.preventDefault();
      return false;
    }
    // Shift+Enter inserts a newline in agent sessions instead of
    // submitting. xterm encodes Enter and Shift+Enter identically (\r);
    // Claude Code treats ESC+CR as "insert newline" (the same sequence
    // its /terminal-setup binds in iTerm/VS Code), and so does Hermes's
    // prompt (escape, enter); OMP binds Ctrl+J (LF).
    // Agent sessions only: in shells ESC+CR is readline M-RET and would
    // surprise.
    if (
      e.type === "keydown" &&
      e.key === "Enter" &&
      e.shiftKey &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !isShellTerm(sid)
    ) {
      const agent = (state.sessions.find((x) => x.id === sid) || {}).agent;
      const newline = agent === "omp" ? "\n" : "\x1b\r";
      invoke("send_input", { sessionId: sid, text: newline }).catch(console.error);
      e.preventDefault();
      return false;
    }
    if (
      e.type === "keydown" &&
      e.altKey &&
      !e.metaKey &&
      !e.ctrlKey &&
      e.key.length === 1 &&
      (!/[a-zA-Z]/.test(e.key) || !state.settings.optionMeta)
    ) {
      invoke("send_input", { sessionId: sid, text: e.key }).catch(console.error);
      e.preventDefault();
      return false;
    }
    return true;
  });

  const fitAddon = new FitAddon.FitAddon();
  term.loadAddon(fitAddon);

  const s = state.sessions.find((x) => x.id === sid);
  state.open.set(sid, {
    kind: isShellTerm(sid) ? "shell" : "claude",
    term,
    fitAddon,
    el,
    name: label || (s ? displayName(s) : sid.slice(0, 8)),
    deferred: defer,
  });

  // Deferred restores keep their saved pane slot and must not steal focus
  // (focusing would resume them); live opens claim the focused pane.
  // Wired before the first fit: the layout's real fit (renderPanes' rAF) lands
  // while `open_session` is in flight, and a resize missed then leaves the PTY
  // at the stale size — Claude drawn in part of the pane.
  term.onResize(({ cols, rows }) => {
    invoke("resize_session", { sessionId: sid, cols, rows }).catch(() => {});
  });
  if (!defer) assignToFocusedPane(sid);
  term.open(el);
  // Clicking into it takes the session back from a phone that sized it for
  // itself (remote `/fit`); a same-size resize changes nothing otherwise.
  if (term.textarea)
    term.textarea.addEventListener("focus", () => invoke("resize_session", { sessionId: sid, cols: term.cols, rows: term.rows }).catch(() => {}));
  wireTerminalDrop(el, sid);
  // GPU-accelerated rendering. The default DOM renderer repaints cells as
  // styled <span>s and, under Claude Code's rapid streaming output (spinners,
  // progressive tokens, statusline redraws), leaves stale/half-refreshed
  // glyphs — the "not native, badly refreshed text" symptom. The WebGL
  // renderer draws the whole grid to one GPU-backed canvas each frame.
  if (el.isConnected) attachWebgl(state.open.get(sid), label || sid);
  fitAddon.fit();

  if (defer) {
    term.writeln("\x1b[90m○ stashed — click to resume\x1b[0m");
  } else {
    try {
      await invoke("open_session", {
        sessionId: sid,
        cols: term.cols,
        rows: term.rows,
      });
      if (s) noteTeamResume(s);
      // A resize sent before the attach finished was refused ("Not attached").
      invoke("resize_session", { sessionId: sid, cols: term.cols, rows: term.rows }).catch(() => {});
    } catch (e) {
      term.writeln(`\x1b[31mFailed to open session: ${e}\x1b[0m`);
    }
  }

  term.onData((data) => {
    // First keystroke on a stashed tab resumes it instead of being lost.
    const en = state.open.get(sid);
    if (en && en.deferred) {
      resumeDeferred(sid);
      return;
    }
    invoke("send_input", { sessionId: sid, text: data }).catch(console.error);
  });
  // Copy-on-select (off by default). The bare WKWebView's navigator.clipboard
  // is unreliable (no secure-context/edit-menu plumbing), so route through the
  // backend clipboard plugin — same path as ⌘C — instead of navigator.clipboard,
  // which silently dropped the copy. Failures are ignored (⌘C still works).
  term.onSelectionChange(() => {
    if (!state.settings.copyOnSelect || !term.hasSelection()) return;
    const text = term.getSelection();
    if (text) invoke("clipboard_write_text", { text }).catch(() => {});
  });
  // BEL (\a) — a script or a shell prompt signalling "done / attention". xterm
  // has no audible bell, so surface it as the toast the rest of the app uses,
  // naming the session so a bell from a background pane is still actionable.
  term.onBell(() => {
    if (!state.settings.bellToast) return;
    const s = state.sessions.find((x) => x.id === sid);
    flashToast(`🔔 ${s ? displayName(s) : label || sid.slice(0, 8)}`);
  });

  // URLs in terminal output are clickable — they open through `openLink`.
  const URL_RE = /https?:\/\/[^\s"'`<>)\]]+/g;
  term.registerLinkProvider({
    provideLinks(y, cb) {
      const line = term.buffer.active.getLine(y - 1);
      if (!line) return cb(undefined);
      const text = line.translateToString(true);
      const links = [];
      URL_RE.lastIndex = 0;
      let m;
      while ((m = URL_RE.exec(text))) {
        links.push({
          range: {
            start: { x: m.index + 1, y },
            end: { x: m.index + m[0].length, y },
          },
          text: m[0],
          activate: (_e, uri) => openLink(uri),
        });
      }
      cb(links.length ? links : undefined);
    },
  });

  applySessionFace(sid);
  if (!defer) focusTerm(sid);
}

/// Resume a deferred (restored-stashed) tab: spawn `claude --resume` and let
/// the daemon replay history + stream output into the existing terminal.
async function resumeDeferred(sid) {
  const entry = state.open.get(sid);
  if (!entry || !entry.deferred) return;
  entry.deferred = false;
  entry.term.clear();
  entry.fitAddon?.fit();
  try {
    await invoke("open_session", {
      sessionId: sid,
      cols: entry.term.cols,
      rows: entry.term.rows,
    });
    const s = state.sessions.find((x) => x.id === sid);
    if (s) noteTeamResume(s);
    invoke("resize_session", { sessionId: sid, cols: entry.term.cols, rows: entry.term.rows }).catch(() => {});
  } catch (e) {
    entry.term.writeln(`\x1b[31mFailed to resume: ${e}\x1b[0m`);
  }
  refreshSessions();
}

/// Close a tab from the top strip. A Claude session is STASHED (process
/// stopped, conversation kept resumable) so that closing its tab and
/// stashing from the sidebar are the same action regardless of origin —
/// they stay linked. Shells are killed (nothing to resume), browser and
/// content tabs just close. For the "leave it running in the background"
/// case, use Detach from the tab context menu.
async function closeTab(sid) {
  // A file tab with unsaved edits asks before it goes.
  if (sid.startsWith("view:file:") && !(await settleFileEdits(sid))) return;
  const entry = state.open.get(sid);
  if (entry && entry.kind === "claude") {
    // A deferred (not-yet-resumed) tab has no live process — it's already
    // stashed on disk, so just drop the placeholder.
    if (!entry.deferred) {
      if ((await teamGuard(state.sessions.find((x) => x.id === sid), "stash")) === false) return;
      await invoke("stash_session", { sessionId: sid }).catch(console.error);
    }
    dropTerminal(sid);
    refreshSessions();
    return;
  }
  await detachSession(sid);
}

/// Detach (keep session running in the backend). Shell terminals are
/// killed instead — a detached shell has nothing to resume. View tabs
/// just close.
async function detachSession(sid) {
  const entry = state.open.get(sid);
  if (entry && entry.kind === "browser") {
    // Closing a browser tab destroys its webview — nothing to keep alive.
    if (entry.created) await invoke("browser_close_tab", { tab: entry.tabId }).catch(() => {});
  } else if (entry && entry.term) {
    try {
      if (isShellTerm(sid)) await invoke("close_terminal", { sessionId: sid });
      else await invoke("close_session", { sessionId: sid });
    } catch (e) {
      console.error("close_session failed:", e);
    }
  }
  dropTerminal(sid);
}

/// Remove the local terminal/view for a tab (after detach/stash/kill/exit).
/// Its pane stays, empty, so the layout survives; closing a pane is its own act.
function dropTerminal(sid) {
  const entry = state.open.get(sid);
  if (!entry) return;
  if (entry.conv) entry.conv.ctl.stop();
  if (entry.term) entry.term.dispose();
  entry.el.remove();
  state.open.delete(sid);
  for (const w of state.workspaces) {
    w.panes = w.panes.map((p) => (p === sid ? null : p));
    // Shell terminals, browser and view tabs leave ownership on close — the
    // session prune intentionally skips them, so nothing else would.
    if (!isRealSessionId(sid)) {
      w.sessions = w.sessions.filter((x) => x !== sid);
    }
  }
  saveWorkspaces();
  if (state.activeTab === sid) syncActiveToFocused();
  renderPanes();
  renderTabs();
  renderSidebar();
}
