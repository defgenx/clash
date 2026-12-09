// The tunnels clash runs in front of the remote page (`remote.tunnel`), one
// descriptor each, read by one renderer in app.js (*Remote access*). The
// backend's counterpart is the `Provider` trait in gui/src-tauri/src/tunnel/.
// Pure; tests in gui/tests/tunnels.test.js. The own-server tunnel (`ssh`)
// has a checklist of its own and is not listed here.
(function () {
  const TUNNELS = [
    {
      id: "tailscale",
      name: "Tailscale",
      // Serve stays on the tailnet; only Funnel puts the page online.
      isPublic: (t) => !!t.tailscaleFunnel,
      found: (t) =>
        t.tailscaleFound
          ? `Tailscale found at ${t.tailscaleFound}. Serve keeps the page on your tailnet: only your devices signed in to it can open it.`
          : "Tailscale is not installed: get it from tailscale.com/download and sign in, then turn this on.",
      missing: (t) =>
        t.tailscalePath ? `No Tailscale at ${t.tailscalePath}.` : "Tailscale is not installed: get it from tailscale.com/download, sign in, then Retry.",
      online: (t) =>
        t.tailscaleFunnel
          ? " Public through Funnel: anyone with the address can reach the page."
          : " Only devices on your tailnet can open it: install Tailscale on your phone and sign in to the same account.",
      fields: (t) => ({
        tailscaleFunnel: { checked: !!t.tailscaleFunnel },
        tailscalePath: { value: t.tailscalePath || "", placeholder: t.tailscaleFound && !t.tailscalePath ? t.tailscaleFound : "found automatically" },
      }),
    },
    {
      id: "cloudflare",
      name: "Cloudflare Tunnel",
      isPublic: () => true,
      found: (t) =>
        t.cloudflaredFound
          ? `cloudflared found at ${t.cloudflaredFound}. ${
              t.cloudflareTokenSet
                ? "A named tunnel's token is stored: its hostname below is the address."
                : "No token: a quick tunnel, with no account and a new trycloudflare.com address at every start."
            }`
          : "cloudflared is not installed (brew install cloudflared, or name the binary below).",
      missing: (t) =>
        t.cloudflarePath ? `No cloudflared at ${t.cloudflarePath}.` : "cloudflared is not installed: brew install cloudflared, then Retry.",
      online: (t, st) =>
        st.previous
          ? ` A new address: it was ${st.previous}, so devices paired there must pair again — a named tunnel keeps one.`
          : t.cloudflareTokenSet
            ? ""
            : " A quick tunnel's address changes when it restarts: a named tunnel keeps one.",
      fields: (t, info) => ({
        cloudflareToken: { value: "", placeholder: t.cloudflareTokenSet ? "•••••• (stored)" : "none: a quick tunnel" },
        publicUrl: {
          value: t.cloudflareTokenSet ? info.publicUrl || "" : "",
          placeholder: "https://clash.example.com",
          disabled: !t.cloudflareTokenSet,
        },
        cloudflarePath: { value: t.cloudflarePath || "", placeholder: t.cloudflaredFound && !t.cloudflarePath ? t.cloudflaredFound : "found on PATH" },
      }),
    },
    {
      id: "ngrok",
      name: "ngrok",
      isPublic: () => true,
      found: (t) => {
        if (!t.found)
          return "ngrok is not installed (brew install ngrok, or name the binary below). Then sign up at ngrok.com and run ngrok config add-authtoken once.";
        const bits = [`ngrok ${t.version ? t.version + " " : ""}found at ${t.found}`];
        if (t.authtokenSource) bits.push(`authtoken from ${t.authtokenSource}`);
        if (t.lastUrl) bits.push(`its address ${t.lastUrl}`);
        const token = t.authtokenSource || t.authtokenSet ? "" : " No authtoken yet: run ngrok config add-authtoken once, or paste one below.";
        return `${bits.join(" · ")}.${token}`;
      },
      missing: (t) => (t.pathSetting ? `No ngrok at ${t.pathSetting}.` : "ngrok is not installed: brew install ngrok, then Retry."),
      online: (t, st) =>
        st.previous ? ` A new address: it was ${st.previous}, so devices paired there must pair again — set a static domain to keep one.` : "",
      fields: (t) => ({
        ngrokDomain: {
          value: t.domain || "",
          placeholder: t.lastUrl ? t.lastUrl.replace(/^https:\/\//, "") + " (ngrok's default)" : "ngrok's default for your account",
        },
        ngrokAuthtoken: {
          value: "",
          placeholder: t.authtokenSet ? "•••••• (stored — overrides ngrok's)" : t.authtokenSource ? `from ${t.authtokenSource}` : "none found",
        },
        ngrokPath: { value: t.pathSetting || "", placeholder: t.found && !t.pathSetting ? t.found : "found on PATH" },
      }),
    },
  ];

  function tunnelOf(id) {
    return TUNNELS.find((d) => d.id === id) || null;
  }

  /// What tunnel `id` is doing, in a sentence; "" while another one is set.
  function tunnelLine(info, id) {
    const d = tunnelOf(id);
    const t = (info && info.tunnel) || {};
    const st = t.status || {};
    if (!d || t.mode !== id) return "";
    if (!info.enabled) return "Starts with the remote page — turn on “Serve the remote page” above.";
    switch (st.state) {
      case "missing":
        return d.missing(t);
      case "starting":
        return `Starting ${d.name}…`;
      case "online":
        return `Online at ${st.url} — the QR code and address use it.${d.online(t, st)}`;
      case "reconnecting":
        return `${d.name} lost its connection and is retrying: ${st.error || "no answer"}.`;
      case "error":
        return `${d.name} stopped: ${(st.error || "it exited").replace(/\.$/, "")}.`;
      default:
        return info.listening ? "Off." : "Waiting for the remote page to serve.";
    }
  }

  /// Everything one tunnel card shows, from `get_remote_info`'s answer.
  function tunnelCard(info, id) {
    const d = tunnelOf(id);
    const t = (info && info.tunnel) || {};
    const st = t.status || {};
    const on = t.mode === id;
    return {
      on,
      found: d.found(t),
      status: tunnelLine(info, id),
      retry: on && !!info.listening && (st.state === "error" || st.state === "missing"),
      // The page that fixes a refusal (an admin setting of the tailnet).
      link: on && st.link ? st.link : null,
      fields: d.fields(t, info),
    };
  }

  /// The question asked before turning a tunnel on, or null when the page
  /// stays private (Tailscale Serve: the tailnet only).
  function tunnelConfirm(info, id, change = {}) {
    const d = tunnelOf(id);
    const t = { ...((info && info.tunnel) || {}), ...change };
    if (!d || !d.isPublic(t)) return null;
    return `Reach this clash from anywhere through ${d.name}? The page goes on the public internet: whoever finds its address can try a pairing code while you show one here, and a paired device's token works from anywhere — unlink a device as soon as you lose it.`;
  }

  /// The Remote access section's one line about how the page is reached,
  /// and whether the public-address field is the tunnel's to fill.
  function tunnelReach(info) {
    const t = (info && info.tunnel) || {};
    const st = t.status || {};
    const d = tunnelOf(t.mode);
    if (d) {
      return {
        line: `${d.name}: ${tunnelLine(info, t.mode)}`,
        publicTaken: true,
        publicNote: `Not used while ${d.name} runs: its address goes in the QR code.`,
      };
    }
    if (t.mode === "ssh") {
      return {
        line: `Your own server: ${st.state === "online" ? `connected at ${st.url}` : st.error || st.state || "off"}.`,
        publicTaken: true,
        publicNote: "Set by “Your own server” below: its domain.",
      };
    }
    return {
      line: info && info.publicUrl ? `Public address: ${info.publicUrl}` : "No tunnel: the page is reachable on the address it listens on only.",
      publicTaken: false,
      publicNote: "For a tunnel or proxy you run yourself, in front of the remote page. Empty: the address it listens on.",
    };
  }

  const api = { TUNNELS, tunnelOf, tunnelLine, tunnelCard, tunnelConfirm, tunnelReach };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
