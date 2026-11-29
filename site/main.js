// Pastel site: theme picker (the app's palettes), OS-aware downloads, install tabs, copy buttons.
(() => {
  const root = document.documentElement;
  root.classList.add("js");

  // ---- themes: [app, strip, well, active, hover, accent, border] light, + surface for dark (src/theme.rs)
  const THEMES = {
    lavender: [["#F4F0F8", "#EAE4F2", "#EFEAF5", "#EEE8FA", "#F1ECF7", "#6F5EC0", "#E2DBEC"], ["#1C1B22", "#17161C", "#141318", "#353046", "#2E2B38", "#B9A8EC", "#34313F", "#25232D"]],
    mint: [["#EFF7F3", "#E1F0E8", "#EAF4EE", "#DDF2E6", "#E9F5EF", "#2F7A59", "#D5E8DD"], ["#19201D", "#151B18", "#121715", "#2C3D35", "#28332E", "#8FD6B4", "#30403A", "#222B27"]],
    peach: [["#FBF3EE", "#F5E6DC", "#F7ECE5", "#FBE3D3", "#F8EEE7", "#A9552D", "#EDDCD0"], ["#221C19", "#1C1714", "#181412", "#43332A", "#362D28", "#F2B48F", "#42362F", "#2D2622"]],
    sky: [["#EFF4FA", "#E1EAF5", "#E9F0F8", "#DCE8F8", "#EBF1F9", "#3D69A8", "#D6E1EE"], ["#1A1E24", "#15191E", "#12151A", "#2C3A4C", "#2A303A", "#9EC3F0", "#323A46", "#232830"]],
    rose: [["#FAF0F3", "#F3E1E7", "#F6E9EE", "#F8DCE5", "#F7ECF0", "#A84A6C", "#EBD6DE"], ["#221A1E", "#1C1519", "#181215", "#45303A", "#372B31", "#F0A6C0", "#42333A", "#2D2328"]],
    sand: [["#F7F4EC", "#EEE8D9", "#F2EEE3", "#EFE6CF", "#F4F0E6", "#85691F", "#E4DCC8"], ["#201E18", "#1A1814", "#161411", "#3D372A", "#332F26", "#E3C77E", "#3E3A2E", "#2A2720"]],
    graphite: [["#F3F3F4", "#E7E7EA", "#EDEDEF", "#E3E3E8", "#EFEFF1", "#5C5F6B", "#DCDCE0"], ["#1C1C1F", "#161619", "#121214", "#34343A", "#2D2D31", "#C4C6D0", "#37373C", "#252528"]],
  };
  const KEYS = ["app", "strip", "well", "active", "hover", "accent", "border", "surface"];
  const media = matchMedia("(prefers-color-scheme: dark)");
  const store = {
    get() { try { return JSON.parse(localStorage.getItem("pastel-site")) || {}; } catch { return {}; } },
    set(v) { try { localStorage.setItem("pastel-site", JSON.stringify(v)); } catch {} },
  };
  let { theme = "lavender", mode = "auto" } = store.get();
  if (!THEMES[theme]) theme = "lavender";

  const hero = document.getElementById("hero-shot");
  const picker = document.getElementById("picker");
  const themeName = document.getElementById("theme-name");

  function paint() {
    const dark = mode === "dark" || (mode === "auto" && media.matches);
    const t = THEMES[theme][dark ? 1 : 0];
    const s = root.style;
    KEYS.forEach((k, i) => s.setProperty("--" + k, t[i] || "#FFFFFF"));
    s.setProperty("--text", dark ? "#ECE9F5" : "#2B2838");
    s.setProperty("--sub", dark ? "#A9A4BC" : "#5F5A70");
    s.setProperty("--on-accent", dark ? t[0] : "#FFFFFF");
    s.setProperty("--shadow", dark ? "rgb(0 0 0 / .35)" : "rgb(30 20 60 / .10)");
    root.dataset.mode = dark ? "dark" : "light";
    document.querySelectorAll('meta[name="theme-color"]').forEach((m) => (m.content = t[1]));
    // the screenshot follows: the real capture of this theme and mode
    // the screenshots follow: real captures in this theme (hero) and mode (all)
    hero.dataset.shot = "img/" + theme;
    document.querySelectorAll("img[data-shot]").forEach((img) => {
      img.closest("picture").querySelectorAll("source").forEach((el) => el.remove());
      img.src = `${img.dataset.shot}-${dark ? "dark" : "light"}.webp`;
    });
    const name = theme[0].toUpperCase() + theme.slice(1);
    themeName.textContent = name;
    hero.alt = hero.alt.replace(/^Pastel( in the \w+ \w+ theme)?/, `Pastel in the ${dark ? "dark" : "light"} ${name} theme`);
  }

  // decode the next capture first, then recolor and swap in one view transition (crossfade)
  function change() {
    // read both groups from the form, so quick successive clicks can't undo each other
    const next = {
      theme: picker.querySelector('input[name="theme"]:checked').value,
      mode: picker.querySelector('input[name="mode"]:checked').value,
    };
    const dark = next.mode === "dark" || (next.mode === "auto" && media.matches);
    const go = () => { ({ theme, mode } = next); paint(); store.set(next); };
    const run = () => document.startViewTransition && !matchMedia("(prefers-reduced-motion: reduce)").matches
      ? document.startViewTransition(go) : go();
    const img = new Image();
    img.src = `img/${next.theme}-${dark ? "dark" : "light"}.webp`;
    img.decode().then(run, run);
  }

  picker.hidden = false;
  picker.querySelector(`input[name="theme"][value="${theme}"]`).checked = true;
  picker.querySelector(`input[name="mode"][value="${mode}"]`).checked = true;
  picker.addEventListener("change", change);
  media.addEventListener("change", () => mode === "auto" && paint());
  if (theme !== "lavender" || mode !== "auto") paint();

  // ---- OS detection (best effort) and the primary download
  const DL = "https://github.com/Zamiul-rashid/pastel-pdf/releases/latest/download/";
  const PICKS = {
    windows: ["Download for Windows", "Installer, 64-bit (.exe)", "Pastel-Setup-x64.exe", "windows", "win"],
    "mac-arm": ["Download for macOS", "Apple Silicon (.dmg)", "Pastel-macOS-arm64.dmg", "mac", "mac"],
    "mac-x64": ["Download for macOS", "Intel (.dmg)", "Pastel-macOS-x64.dmg", "mac", "mac"],
    linux: ["Download for Linux", "Debian and Ubuntu (.deb), about 7.7 MB", "pastel-pdf_amd64.deb", "linux", "apt"],
  };

  function macArch() {
    try {
      const gl = document.createElement("canvas").getContext("webgl");
      const ext = gl && gl.getExtension("WEBGL_debug_renderer_info");
      const r = ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : "";
      if (/Intel|AMD|Radeon|NVIDIA/i.test(r)) return "mac-x64";
    } catch {}
    return "mac-arm"; // Safari reports "Apple GPU" on both; Apple Silicon is the likelier case today
  }

  async function detect() {
    const ua = navigator.userAgent;
    const uad = navigator.userAgentData;
    const plat = (uad && uad.platform) || navigator.platform || "";
    if (/Android|iPhone|iPad|iPod/i.test(ua) || (/Mac/.test(plat) && navigator.maxTouchPoints > 1)) return null;
    if (/Win/i.test(plat) || /Windows/.test(ua)) return "windows";
    if (/Mac/i.test(plat) || /Mac OS X/.test(ua)) {
      if (uad && uad.getHighEntropyValues) {
        try {
          const { architecture } = await uad.getHighEntropyValues(["architecture"]);
          if (architecture === "arm") return "mac-arm";
          if (architecture === "x86") return "mac-x64";
        } catch {}
      }
      return macArch();
    }
    if (/Linux|X11|CrOS/i.test(plat + ua)) return "linux";
    return null;
  }

  let installDefault = null;
  detect().then((pick) => {
    if (!pick) return;
    const [title, sub, file, os, tab] = PICKS[pick];
    const a = document.getElementById("primary-dl");
    a.href = DL + file;
    document.getElementById("primary-title").textContent = title;
    document.getElementById("primary-sub").textContent = sub;
    document.querySelector(`.os[data-os="${os}"]`).classList.add("is-yours");
    const li = document.querySelector(`[data-pick="${pick}"]`);
    if (li) li.classList.add("is-pick");
    if (os === "mac") {
      document.querySelectorAll("kbd.cmd").forEach((k) => { k.textContent = "⌘"; k.setAttribute("aria-label", "Command"); });
      document.getElementById("sc-note").textContent = "On macOS, ⌘ is the Command key. The same list lives in Pastel's settings panel.";
    }
    installDefault = tab;
    if (!location.hash.startsWith("#install-")) select(tab, false);
  });

  // ---- install tabs
  const tabs = [...document.querySelectorAll('[role="tab"]')];
  const tablist = document.querySelector('[role="tablist"]');
  tablist.hidden = false;
  function select(id, focus) {
    tabs.forEach((t) => {
      const on = t.id === "t-" + id;
      t.setAttribute("aria-selected", on);
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
      if (on && focus) t.focus();
    });
  }
  tabs.forEach((t, i) => {
    t.addEventListener("click", () => select(t.id.slice(2), false));
    t.addEventListener("keydown", (e) => {
      const n = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (e.key === "Home" || e.key === "End") {
        e.preventDefault();
        select(tabs[e.key === "Home" ? 0 : tabs.length - 1].id.slice(2), true);
      } else if (n) {
        e.preventDefault();
        select(tabs[(i + n + tabs.length) % tabs.length].id.slice(2), true);
      }
    });
  });
  const fromHash = () => {
    const m = location.hash.match(/^#install-(\w+)$/);
    if (m && document.getElementById("t-" + m[1])) select(m[1], false);
  };
  select(installDefault || "apt", false);
  fromHash();
  addEventListener("hashchange", fromHash);
  document.querySelectorAll("[data-tab]").forEach((a) =>
    a.addEventListener("click", () => select(a.dataset.tab, false)));

  // ---- the tab strip follows the reader, like the app's active tab
  const navTabs = [...document.querySelectorAll(".tabs .tab")].filter((t) => !t.classList.contains("tab-gh"));
  const spy = new IntersectionObserver((entries) => {
    entries.forEach((e) => {
      if (!e.isIntersecting) return;
      const id = e.target.id; // the hero has none: home tab
      navTabs.forEach((t) => {
        const on = id ? t.getAttribute("href") === "#" + id : t.classList.contains("tab-home");
        if (on) t.setAttribute("aria-current", id ? "location" : "page"); else t.removeAttribute("aria-current");
      });
    });
  }, { rootMargin: "-45% 0px -54% 0px" });
  ["features", "download", "install", "shortcuts"].forEach((id) => spy.observe(document.getElementById(id)));
  document.querySelectorAll(".hero, .stage").forEach((el) => spy.observe(el));

  // ---- copy buttons on every command
  const live = document.getElementById("live");
  const ICON = '<svg class="i" viewBox="0 0 20 20" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2"/><path d="M13 7V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2h2"/></svg>';
  const DONE = '<svg class="i" viewBox="0 0 20 20" aria-hidden="true"><path d="m4 10.5 4 4 8-9"/></svg>';
  document.querySelectorAll("pre").forEach((pre) => {
    const wrap = document.createElement("div");
    wrap.className = "code";
    pre.replaceWith(wrap);
    wrap.append(pre);
    const b = document.createElement("button");
    b.type = "button";
    b.className = "copy-btn";
    b.innerHTML = ICON + "<span>Copy</span>";
    b.setAttribute("aria-label", "Copy command: " + pre.textContent.slice(0, 60));
    b.addEventListener("click", async () => {
      const text = pre.textContent;
      try {
        await navigator.clipboard.writeText(text);
      } catch {
        const r = document.createRange();
        r.selectNodeContents(pre);
        getSelection().removeAllRanges();
        getSelection().addRange(r);
        try { document.execCommand("copy"); } catch {}
      }
      b.classList.add("done");
      b.innerHTML = DONE + "<span>Copied</span>";
      live.textContent = "Copied to clipboard";
      clearTimeout(b.t);
      b.t = setTimeout(() => { b.classList.remove("done"); b.innerHTML = ICON + "<span>Copy</span>"; live.textContent = ""; }, 1800);
    });
    wrap.append(b);
  });
})();
