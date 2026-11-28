/* FitGal-DL site: demo loop, release lookup, reveals, tickers, lightbox. No dependencies. */
(() => {
  "use strict";
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));

  /* ---------- reveals and tickers ---------- */
  const tick = (el) => {
    const to = Number(el.dataset.count);
    if (motion.matches || !to) return;
    const t0 = performance.now(), dur = 900;
    const step = (now) => {
      const p = clamp((now - t0) / dur);
      el.textContent = String(Math.round(to * (1 - Math.pow(1 - p, 3))));
      if (p < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  };
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      e.target.classList.add("in");
      $$("[data-count]", e.target).forEach(tick);
      io.unobserve(e.target);
    }
  }, { threshold: 0.12, rootMargin: "0px 0px -6% 0px" });
  $$(".reveal").forEach((el) => io.observe(el));
  const heroCount = $("h1 [data-count]");
  if (heroCount) tick(heroCount);

  /* ---------- live demo ---------- */
  const root = $("#demoRoot");
  if (root) {
    const FILES = [
      { gb: 1.0, s: 5.0 }, { gb: 1.0, s: 5.3 }, { gb: 1.0, s: 5.6 },
      { gb: 1.0, s: 8.4 }, { gb: 0.8, s: 8.7 }, { gb: 0.7, s: 9.0 }, { gb: 0.4, s: 11.4 },
    ];
    const SPEED_PER = 3.4; // seconds per GB in the sped-up loop
    for (const f of FILES) { f.d = f.gb * SPEED_PER; f.e = f.s + f.d; }
    const TOTAL = FILES.reduce((a, f) => a + f.gb, 0);
    const PH = [0, 2.2, 5, 13, 17, 19.5, 23];
    const LOOP = 30;
    const COLOR = {
      idle: "var(--st-paused)", resolving: "var(--st-resolving)", queued: "var(--st-queued)",
      downloading: "var(--st-downloading)", done: "var(--st-done)", extracting: "var(--st-extracting)",
      waiting: "var(--st-waiting)",
    };
    const els = {
      total: $("#dTotal"), active: $("#dActive"), status: $("#dStatus"), dot: $("#dDot"),
      speed: $("#dSpeed"), eta: $("#dEta"), files: $("#dFiles"), bytes: $("#dBytes"),
      pct: $("#dPct"), detail: $("#dDetail"), main: $("#dMain"), sum: $("#dFilesSum"),
      bar: $("#dBar"), bdl: $(".b-dl", root), bdone: $(".b-done", root), bext: $(".b-ext", root),
      sbSt: $("#sbSt"), sbBar: $("#sbBar"), sbLive: $("#sbLive"),
    };
    const rows = $$("#dFilesList .f").map((li) => ({
      li, bar: $(".fb i", li), st: $(".fs", li), c: "", t: "", p: -1,
    }));
    const steps = $$("#dSteps button");
    const cache = new Map();
    const setText = (el, v) => { if (cache.get(el) !== v) { cache.set(el, v); el.textContent = v; } };
    const setTf = (el, v) => { const s = "scaleX(" + v.toFixed(4) + ")"; if (cache.get(el) !== s) { cache.set(el, s); el.style.transform = s; } };
    const setCls = (el, c, on) => { if (cache.get(el + c) !== on) { cache.set(el + c, on); el.classList.toggle(c, on); } };
    const mmss = (s) => { s = Math.max(0, Math.round(s)); return Math.floor(s / 60) + "m " + String(s % 60).padStart(2, "0") + "s"; };
    const phaseOf = (t) => { let i = 0; PH.forEach((p, k) => { if (t >= p) i = k; }); return i; };

    const render = (t) => {
      const ph = phaseOf(t);
      let doneGb = 0, dlGb = 0, active = 0, nDone = 0;
      FILES.forEach((f, i) => {
        const r = rows[i];
        const res = 2.2 + i * 0.3;
        let st, txt = "", frac = 0;
        if (t < res) { st = "idle"; txt = "pasted"; }
        else if (t < res + 0.6 && t < f.s) { st = "resolving"; txt = "resolving"; }
        else if (t < f.s) { st = "queued"; txt = "queued"; }
        else if (t < f.e) {
          st = "downloading"; frac = (t - f.s) / f.d; active++;
          dlGb += f.gb * frac;
          txt = Math.round(frac * 100) + "% · " + (13.5 + 3 * Math.sin(t * 4 + i * 2)).toFixed(1) + " MB/s";
        } else { st = "done"; frac = 1; doneGb += f.gb; nDone++; txt = "done"; }
        if (r.c !== st) { r.c = st; r.li.style.setProperty("--c", COLOR[st]); }
        setText(r.st, txt);
        setTf(r.bar, st === "downloading" ? frac : st === "done" ? 1 : 0);
      });

      const speed = active ? active * 14.2 + 2.2 * Math.sin(t * 5) : 0;
      const remain = TOTAL - doneGb - dlGb;
      const live = ph === 2 && active > 0;
      setText(els.total, live ? speed.toFixed(1) + " MB/s" : "0.0 MB/s");
      setText(els.active, (ph >= 1 && ph <= 3 ? Math.max(active, ph === 1 ? 1 : 0) : 0) + " active");
      setText(els.speed, live ? speed.toFixed(1) + " MB/s" : "—");
      setText(els.eta, live ? mmss(remain * 1024 / speed) : "—");
      setText(els.files, nDone + " / " + FILES.length);
      setText(els.sum, nDone + " done" + (active ? " · " + active + " active" : ""));
      const got = doneGb + dlGb;
      setText(els.bytes, (ph < 2 ? "—" : got.toFixed(1) + " GB") + " / " + TOTAL.toFixed(1) + " GB");

      let pct = got / TOTAL;
      const extP = ph === 3 ? clamp((t - 13) / 4) : 0;
      setTf(els.bdone, doneGb / TOTAL);
      setTf(els.bdl, (doneGb + dlGb) / TOTAL);
      setTf(els.bext, extP);
      setCls(els.bar, "live", live || ph === 3);
      let pctTxt = Math.round(pct * 100) + "%";

      let status, color, detail = "", dAmber = false, main = "PAUSE", mode = "", sb, sbColor = "var(--st-done)", sbFrac = pct;
      if (ph === 0) { status = "3 inputs, 1 game"; color = "queued"; sb = "pasted"; sbColor = "var(--st-queued)"; sbFrac = 0; main = "START"; }
      else if (ph === 1) { status = "resolving links"; color = "resolving"; sb = "resolving"; sbColor = "var(--st-resolving)"; sbFrac = 0; }
      else if (ph === 2) { status = "downloading"; color = "downloading"; sb = Math.round(pct * 100) + "%"; sbColor = "var(--st-downloading)"; }
      else if (ph === 3) {
        status = "extracting with 7-Zip"; color = "extracting"; pctTxt = "extracting · " + Math.round(extP * 100) + "%";
        detail = "7z x …part01.rar · " + (extP * 14.8).toFixed(1) + " GB written"; sb = "extracting · " + Math.round(extP * 100) + "%"; sbColor = "var(--st-extracting)"; sbFrac = extP; main = "CANCEL"; mode = "busy";
      } else if (ph === 4) {
        const n = Math.round(clamp((t - 17) / 2.2) * 412);
        status = "checking MD5 lists"; color = "downloading"; pctTxt = "MD5 · " + n + " / 412";
        detail = "fg-verify.md5 · " + n + " of 412 files match"; sb = "checking · " + n + "/412"; sbColor = "var(--st-downloading)"; sbFrac = n / 412; main = "CANCEL"; mode = "busy";
      } else if (ph === 5 && t < 21) {
        status = "ready to install"; color = "waiting"; pctTxt = "ready"; detail = "Waiting for you: setup.exe has not been run."; dAmber = true;
        sb = "ready to install"; sbColor = "var(--st-waiting)"; sbFrac = 1; main = "INSTALL"; mode = "ready";
      } else if (ph === 5) {
        status = "installing"; color = "extracting"; pctTxt = "installing"; detail = "setup.exe running…"; sb = "installing"; sbColor = "var(--st-extracting)"; sbFrac = 1; main = "INSTALLING"; mode = "busy";
      } else {
        status = "installed · played 0 min"; color = "done"; pctTxt = "done"; detail = "Installed. Executable found: HollowQuarry.exe"; sb = "installed · 0 min played"; sbFrac = 1; main = "PLAY"; mode = "play";
      }
      setText(els.pct, pctTxt);
      setText(els.status, status);
      if (cache.get("dot") !== color) { cache.set("dot", color); els.dot.style.background = COLOR[color]; }
      setText(els.detail, detail || "\u00a0");
      setCls(els.detail, "amber", dAmber);
      setText(els.main, main);
      if (els.main.dataset.m !== mode) els.main.dataset.m = mode;
      setText(els.sbSt, sb);
      setTf(els.sbBar, sbFrac);
      if (cache.get("sbc") !== sbColor) { cache.set("sbc", sbColor); els.sbBar.style.background = sbColor; }
      steps.forEach((b, i) => { if (i === ph) b.setAttribute("aria-current", "step"); else b.removeAttribute("aria-current"); });
    };

    let t = 0, last = 0, playing = false, userPaused = motion.matches, visible = false, raf = 0;
    const toggle = $("#dToggle");
    const syncBtn = () => { toggle.textContent = userPaused ? "Play loop" : "Pause loop"; toggle.setAttribute("aria-pressed", String(userPaused)); };
    const frame = (now) => {
      raf = 0;
      if (!playing) return;
      t += Math.min(0.1, (now - last) / 1000);
      last = now;
      if (t >= LOOP) t = 0;
      render(t);
      raf = requestAnimationFrame(frame);
    };
    const update = () => {
      playing = !userPaused && visible && !document.hidden && !motion.matches;
      if (playing && !raf) { last = performance.now(); raf = requestAnimationFrame(frame); }
    };
    new IntersectionObserver((es) => { visible = es[0].isIntersecting; update(); }, { threshold: 0.05 }).observe(root);
    document.addEventListener("visibilitychange", update);
    motion.addEventListener("change", () => { userPaused = motion.matches; syncBtn(); update(); });
    toggle.addEventListener("click", () => { userPaused = !userPaused; syncBtn(); update(); });
    steps.forEach((b) => b.addEventListener("click", () => {
      t = Number(b.dataset.seek); userPaused = true; syncBtn(); update(); render(t);
    }));
    t = motion.matches ? 9.5 : 0;
    syncBtn();
    render(t);
  }

  /* ---------- releases ---------- */
  const REPO = "senuka-b/FitGal-DL";
  const FALLBACK = "https://github.com/" + REPO + "/releases/latest";
  const ua = navigator.userAgentData?.platform || navigator.platform || "";
  const uaS = navigator.userAgent;
  const os = /android|iphone|ipad/i.test(uaS) ? "other" : /win/i.test(ua + uaS) ? "win" : /linux|x11/i.test(ua + uaS) ? "linux" : "other";
  const mb = (n) => (n / 1048576).toFixed(1) + " MB";
  const PICK = { exe: /x64-setup\.exe$/i, msi: /\.msi$/i, appimage: /\.AppImage$/i, deb: /\.deb$/i, rpm: /\.rpm$/i };

  const mark = () => {
    if (os === "win") $("#plat-win")?.classList.add("is-mine");
    if (os === "linux") $("#plat-linux")?.classList.add("is-mine");
    const note = $("#dl-note");
    if (os === "other" && note) note.textContent = "There is no macOS build; the Windows and Linux builds are below.";
  };
  mark();

  const apply = (rel) => {
    const assets = rel.assets || [];
    const found = {};
    for (const [k, re] of Object.entries(PICK)) found[k] = assets.find((a) => re.test(a.name));
    for (const a of $$("[data-asset]")) {
      const hit = found[a.dataset.asset];
      if (!hit) continue;
      a.href = hit.browser_download_url;
      $(".af", a).innerHTML = "";
      $(".af", a).append(mb(hit.size));
      const nm = document.createElement("i");
      nm.textContent = hit.name;
      $(".af", a).append(nm);
    }
    const ver = rel.tag_name || "";
    const when = rel.published_at ? new Date(rel.published_at).toISOString().slice(0, 10) : "";
    const dv = $("#dl-ver");
    if (dv && ver) dv.textContent = "Latest: " + ver + (when ? ", released " + when : "") + ".";
    const fv = $("#foot-ver");
    if (fv && ver) fv.textContent = ver;

    const key = os === "win" ? "exe" : os === "linux" ? "appimage" : null;
    const btn = $("#hero-dl"), label = $("#hero-dl-label"), meta = $("#hero-meta");
    const hit = key && found[key];
    if (hit) {
      btn.href = hit.browser_download_url;
      label.textContent = os === "win" ? "Download for Windows" : "Download for Linux (.AppImage)";
      meta.textContent = "Free and open source. Windows 10/11 and Linux. The " + (os === "win" ? "installer" : "AppImage") + " is " + mb(hit.size) + " (" + ver + ").";
    } else if (ver) {
      btn.href = "#download";
      label.textContent = "Download " + ver;
      meta.textContent = "Free and open source. Windows 10/11 and Linux. Latest is " + ver + ".";
    }
  };

  const loadRelease = async () => {
    try {
      const cached = sessionStorage.getItem("fg-rel");
      if (cached) { const c = JSON.parse(cached); if (Date.now() - c.at < 600000) return apply(c.rel); }
    } catch (_) { /* storage blocked */ }
    try {
      const ctl = new AbortController();
      const to = setTimeout(() => ctl.abort(), 8000);
      const res = await fetch("https://api.github.com/repos/" + REPO + "/releases/latest", { headers: { Accept: "application/vnd.github+json" }, signal: ctl.signal });
      clearTimeout(to);
      if (!res.ok) throw new Error(String(res.status));
      const rel = await res.json();
      try { sessionStorage.setItem("fg-rel", JSON.stringify({ at: Date.now(), rel })); } catch (_) { /* ignore */ }
      apply(rel);
    } catch (_) {
      $$("[data-asset]").forEach((a) => { a.href = FALLBACK; });
      const dv = $("#dl-ver");
      if (dv) dv.textContent = "Could not reach the GitHub API; the buttons open the latest release page.";
    }
  };
  loadRelease();

  /* ---------- lightbox ---------- */
  const lb = $("#lb");
  if (lb && typeof lb.showModal === "function") {
    const shots = $$(".shot");
    let cur = 0, opener = null;
    const show = (i) => {
      cur = (i + shots.length) % shots.length;
      const b = shots[cur];
      const img = $("#lbImg");
      img.src = b.dataset.full;
      img.alt = $("img", b).alt;
      $("#lbCap").textContent = b.dataset.cap || "";
    };
    shots.forEach((b, i) => b.addEventListener("click", () => { opener = b; show(i); lb.showModal(); }));
    $("#lbPrev").addEventListener("click", () => show(cur - 1));
    $("#lbNext").addEventListener("click", () => show(cur + 1));
    $("#lbClose").addEventListener("click", () => lb.close());
    lb.addEventListener("click", (e) => { if (e.target === lb) lb.close(); });
    lb.addEventListener("keydown", (e) => {
      if (e.key === "ArrowLeft") show(cur - 1);
      if (e.key === "ArrowRight") show(cur + 1);
    });
    lb.addEventListener("close", () => opener && opener.focus());
  } else {
    $$(".shot").forEach((b) => { b.style.cursor = "default"; });
  }
})();
