/* Leyra site behaviour: theme, search, copy buttons, docs navigation and the hero merge demo. */
(() => {
  const root = document.body.dataset.root || "";
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  /* ---------- Theme ---------- */
  const store = {
    get: (k) => {
      try {
        return localStorage.getItem(k);
      } catch {
        return null;
      }
    },
    set: (k, v) => {
      try {
        localStorage.setItem(k, v);
      } catch {
        /* storage unavailable: theme lasts for this page only */
      }
    }
  };
  const currentTheme = () =>
    document.documentElement.dataset.theme || (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  document.querySelectorAll("[data-theme-toggle]").forEach((btn) => {
    const label = () => btn.setAttribute("aria-label", currentTheme() === "dark" ? "Switch to light mode" : "Switch to dark mode");
    label();
    btn.addEventListener("click", () => {
      const next = currentTheme() === "dark" ? "light" : "dark";
      document.documentElement.dataset.theme = next;
      store.set("leyra-theme", next);
      label();
    });
  });

  /* ---------- Modifier key labels ---------- */
  document.querySelectorAll("[data-mod-key]").forEach((el) => {
    el.textContent = isMac ? "⌘K" : "Ctrl K";
  });

  /* ---------- Copy buttons ---------- */
  document.querySelectorAll(".code, .terminal").forEach((block) => {
    const pre = block.querySelector("pre");
    if (!pre || block.hasAttribute("data-no-copy")) return;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "copy-btn";
    btn.textContent = "Copy";
    btn.setAttribute("aria-label", "Copy code to clipboard");
    btn.addEventListener("click", async () => {
      const clone = pre.cloneNode(true);
      clone.querySelectorAll(".c-prompt, .c-out").forEach((n) => n.remove());
      const text = clone.textContent.replace(/\n{2,}/g, "\n").trim();
      try {
        await navigator.clipboard.writeText(text);
        btn.textContent = "Copied";
      } catch {
        btn.textContent = "Press Ctrl C";
        const range = document.createRange();
        range.selectNodeContents(pre);
        const sel = window.getSelection();
        sel.removeAllRanges();
        sel.addRange(range);
      }
      btn.dataset.copied = "";
      setTimeout(() => {
        btn.textContent = "Copy";
        delete btn.dataset.copied;
      }, 1600);
    });
    block.appendChild(btn);
  });

  /* ---------- Docs: mobile navigation ---------- */
  const navToggle = document.querySelector("[data-nav-toggle]");
  const sidebar = document.querySelector("[data-sidebar]");
  if (navToggle && sidebar) {
    const setOpen = (open) => {
      if (open) sidebar.dataset.open = "";
      else delete sidebar.dataset.open;
      navToggle.setAttribute("aria-expanded", String(open));
      navToggle.setAttribute("aria-label", open ? "Close docs navigation" : "Open docs navigation");
    };
    navToggle.addEventListener("click", () => setOpen(!sidebar.hasAttribute("data-open")));
    sidebar.addEventListener("click", (e) => {
      if (e.target.closest("a")) setOpen(false);
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && sidebar.hasAttribute("data-open")) setOpen(false);
    });
    sidebar.querySelector('[aria-current="page"]')?.scrollIntoView({ block: "center" });
  }

  /* ---------- Docs: highlight the current section in "On this page" ---------- */
  const tocLinks = [...document.querySelectorAll(".toc a")];
  if (tocLinks.length) {
    const byId = new Map(tocLinks.map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
    const heads = [...document.querySelectorAll(".prose h2[id]")];
    let queued = false;
    const update = () => {
      queued = false;
      // The current section is the last heading above a line a third of the way down the viewport.
      const line = Math.min(window.innerHeight * 0.33, 260);
      let active = heads[0];
      for (const h of heads) {
        if (h.getBoundingClientRect().top <= line) active = h;
        else break;
      }
      // At the very bottom, the last section wins even if its heading never reaches the line.
      if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 4) active = heads[heads.length - 1];
      tocLinks.forEach((a) => delete a.dataset.active);
      if (active) byId.get(active.id)?.setAttribute("data-active", "");
    };
    const schedule = () => {
      if (!queued) {
        queued = true;
        setTimeout(update, 60);
      }
    };
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    update();
  }

  /* ---------- Search ---------- */
  const dialog = document.querySelector("[data-search-dialog]");
  const input = document.querySelector("[data-search-input]");
  const list = document.querySelector("[data-search-results]");
  const empty = document.querySelector("[data-search-empty]");
  let selected = 0;

  const escapeHtml = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const highlight = (text, terms) => {
    let out = escapeHtml(text);
    for (const t of terms) {
      if (t.length < 2) continue;
      out = out.replace(new RegExp(`(${t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi"), "<mark>$1</mark>");
    }
    return out;
  };
  const snippet = (text, terms) => {
    const lower = text.toLowerCase();
    const idx = Math.min(...terms.map((t) => lower.indexOf(t)).filter((i) => i >= 0), Infinity);
    if (!isFinite(idx) || idx < 40) return text.slice(0, 140);
    return "…" + text.slice(idx - 30, idx + 110);
  };

  const search = (q) => {
    const index = window.LEYRA_SEARCH || [];
    const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) {
      return index.filter((e) => !e.s).map((e) => ({ e, score: 0 }));
    }
    return index
      .map((e) => {
        const title = e.t.toLowerCase();
        const section = (e.s || "").toLowerCase();
        const text = e.x.toLowerCase();
        let score = 0;
        for (const t of terms) {
          let s = 0;
          if (section.includes(t)) s = section.startsWith(t) ? 6 : 4;
          if (title.includes(t)) s = Math.max(s, e.s ? 2 : 5);
          if (!s && text.includes(t)) s = 1;
          if (!s) return { e, score: 0 };
          score += s;
        }
        return { e, score };
      })
      .filter((r) => r.score > 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, 14);
  };

  const renderResults = () => {
    const q = input.value.trim();
    const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
    const results = search(q);
    selected = 0;
    list.innerHTML = results
      .map(({ e }, i) => {
        const title = e.s ? e.s : e.t;
        const path = e.s ? `${e.g} / ${e.t}` : e.g;
        return `<li><a href="${root}${e.u}" role="option" aria-selected="${i === 0}"><span class="r-path">${escapeHtml(path)}</span><span class="r-title">${highlight(
          title,
          terms
        )}</span>${e.x ? `<span class="r-text">${highlight(snippet(e.x, terms), terms)}</span>` : ""}</a></li>`;
      })
      .join("");
    empty.hidden = results.length > 0;
  };

  const moveSelection = (delta) => {
    const links = [...list.querySelectorAll("a")];
    if (!links.length) return;
    links[selected]?.setAttribute("aria-selected", "false");
    selected = (selected + delta + links.length) % links.length;
    links[selected].setAttribute("aria-selected", "true");
    links[selected].scrollIntoView({ block: "nearest" });
  };

  const openSearch = () => {
    if (!dialog || dialog.open) return;
    dialog.showModal();
    input.value = "";
    renderResults();
    input.focus();
  };

  if (dialog && input) {
    document.querySelectorAll("[data-search-open]").forEach((b) => b.addEventListener("click", openSearch));
    input.addEventListener("input", renderResults);
    input.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        moveSelection(1);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        moveSelection(-1);
      } else if (e.key === "Enter") {
        e.preventDefault();
        const link = list.querySelectorAll("a")[selected];
        if (link) {
          dialog.close();
          window.location.href = link.href;
        }
      }
    });
    list.addEventListener("click", (e) => {
      if (e.target.closest("a")) dialog.close();
    });
    dialog.addEventListener("click", (e) => {
      if (e.target === dialog) dialog.close();
    });
    document.addEventListener("keydown", (e) => {
      const typing = /INPUT|TEXTAREA|SELECT/.test(document.activeElement?.tagName || "") || document.activeElement?.isContentEditable;
      if ((e.key === "k" || e.key === "K") && (isMac ? e.metaKey : e.ctrlKey)) {
        e.preventDefault();
        openSearch();
      } else if (e.key === "/" && !typing) {
        e.preventDefault();
        openSearch();
      }
    });
  }

  /* ---------- Hero: offline merge demo ---------- */
  const demo = document.querySelector("[data-merge-demo]");
  if (!demo) return;

  const panes = {
    ayla: demo.querySelector('[data-pane="ayla"]'),
    deniz: demo.querySelector('[data-pane="deniz"]')
  };
  const statusEl = demo.querySelector("[data-demo-status]");
  const stepEls = [...demo.querySelectorAll("[data-demo-steps] span")];
  const button = demo.querySelector("[data-demo-btn]");

  const base = [
    { id: "a", text: "Confirm the venue" },
    { id: "b", text: "Write release notes" },
    { id: "c", text: "Record the demo video" }
  ];
  const aylaEdits = [
    { id: "a", text: "Confirm the venue", done: true, local: "ayla" },
    { id: "b", text: "Write release notes" },
    { id: "c", text: "Record the demo video" },
    { id: "d", text: "Send invites to the beta group", local: "ayla" }
  ];
  const denizEdits = [
    { id: "a", text: "Confirm the venue" },
    { id: "b", text: "Write release notes for v1.2", local: "deniz" },
    { id: "c", text: "Record the demo video" },
    { id: "e", text: "Book a room for the launch call", local: "deniz" }
  ];
  const merged = (viewer) => {
    const other = viewer === "ayla" ? "deniz" : "ayla";
    const from = (who) => (who === other ? { from: other } : {});
    return [
      { id: "a", text: "Confirm the venue", done: true, ...from("ayla") },
      { id: "b", text: "Write release notes for v1.2", ...from("deniz") },
      { id: "c", text: "Record the demo video" },
      { id: "d", text: "Send invites to the beta group", ...from("ayla") },
      { id: "e", text: "Book a room for the launch call", ...from("deniz") }
    ];
  };

  /** Each step: what both panes show, the caption, and which blocks to type out. */
  const steps = [
    {
      status: "<strong>Ayla and Deniz have the same page open.</strong> Every keystroke reaches the other screen in real time.",
      ayla: { net: "online", blocks: base, caret: "a" },
      deniz: { net: "online", blocks: base, caret: "b" },
      hold: 2200
    },
    {
      status: "<strong>Deniz's train goes into a tunnel.</strong> The page stays editable; the app keeps its changes on the laptop's disk.",
      ayla: { net: "online", blocks: base, caret: "a" },
      deniz: { net: "offline", blocks: base, caret: "b", note: "Offline. Edits are saved on this device." },
      hold: 2400
    },
    {
      status: "<strong>Both keep working.</strong> Ayla ticks off the venue and adds a task. Deniz edits the release notes line and adds one too.",
      ayla: { net: "online", blocks: aylaEdits, caret: "d", type: ["d"] },
      deniz: { net: "offline", blocks: denizEdits, caret: "e", type: ["b", "e"], note: "2 changes waiting to sync" },
      hold: 2000
    },
    {
      status: "<strong>Deniz is back online.</strong> The laptop sends only the updates the server hasn't seen yet.",
      ayla: { net: "online", blocks: aylaEdits, caret: "d" },
      deniz: { net: "syncing", blocks: denizEdits, caret: "e", note: "Sending 2 changes" },
      hold: 1500
    },
    {
      status: "<strong>Both sets of edits are kept.</strong> No conflict dialog and nothing lost: Yjs merges the two histories, block by block.",
      ayla: { net: "online", blocks: merged("ayla"), caret: "d" },
      deniz: { net: "online", blocks: merged("deniz"), caret: "e" },
      hold: 0
    }
  ];

  const netLabel = { online: "Online", offline: "Offline", syncing: "Syncing" };
  let timers = [];
  let running = false;
  let current = -1;

  const clearTimers = () => {
    timers.forEach(clearTimeout);
    timers = [];
  };
  const later = (fn, ms) => timers.push(setTimeout(fn, ms));

  const renderPane = (who, state, typedLength) => {
    const pane = panes[who];
    const net = pane.querySelector("[data-net]");
    net.dataset.state = state.net;
    net.textContent = netLabel[state.net];
    if (state.net === "offline" || state.net === "syncing") pane.dataset.offline = "";
    else delete pane.dataset.offline;
    pane.querySelector("[data-note]").textContent = state.note || "";
    const ul = pane.querySelector("[data-blocks]");
    ul.innerHTML = "";
    for (const b of state.blocks) {
      const li = document.createElement("li");
      li.className = "blk";
      if (b.done) li.dataset.done = "";
      if (b.local) li.dataset.local = b.local;
      if (b.from) li.dataset.from = b.from;
      const box = document.createElement("span");
      box.className = "blk-box";
      box.setAttribute("aria-hidden", "true");
      const text = document.createElement("span");
      text.className = "blk-text";
      const shown = typedLength && b.id in typedLength ? b.text.slice(0, typedLength[b.id]) : b.text;
      text.textContent = shown;
      if (state.caret === b.id && running) {
        const caret = document.createElement("span");
        caret.className = "caret";
        caret.dataset.name = who === "ayla" ? "Ayla" : "Deniz";
        caret.setAttribute("aria-hidden", "true");
        text.appendChild(caret);
      }
      li.append(box, text);
      ul.appendChild(li);
    }
  };

  /** Text the block had before this step, so typing starts from there rather than from empty. */
  const priorText = (who, stepIndex, id) => {
    const prev = steps[stepIndex - 1]?.[who].blocks.find((b) => b.id === id);
    return prev ? prev.text : "";
  };

  const showStep = (i, animate) => {
    current = i;
    const step = steps[i];
    statusEl.innerHTML = step.status;
    stepEls.forEach((s, k) => (k <= i ? (s.dataset.on = "") : delete s.dataset.on));
    for (const who of ["ayla", "deniz"]) {
      const state = step[who];
      if (!animate || !state.type) {
        renderPane(who, state);
        continue;
      }
      const lengths = {};
      const targets = {};
      for (const id of state.type) {
        const full = state.blocks.find((b) => b.id === id).text;
        const start = priorText(who, i, id);
        lengths[id] = full.startsWith(start) ? start.length : 0;
        targets[id] = full.length;
      }
      // Type the blocks one after another, about 45 ms per character.
      let delay = who === "deniz" ? 350 : 0;
      for (const id of state.type) {
        for (let n = lengths[id] + 1; n <= targets[id]; n++) {
          later(() => {
            lengths[id] = n;
            renderPane(who, { ...state, caret: id }, { ...lengths });
          }, delay);
          delay += 45;
        }
        delay += 250;
      }
      renderPane(who, { ...state, caret: state.type[0] }, { ...lengths });
      step._typingMs = Math.max(step._typingMs || 0, delay);
    }
  };

  const finish = () => {
    clearTimers();
    running = false;
    showStep(steps.length - 1, false);
    button.textContent = "Replay";
    button.setAttribute("aria-label", "Replay the offline merge demo");
  };

  const play = () => {
    clearTimers();
    running = true;
    button.textContent = "Skip to the end";
    button.setAttribute("aria-label", "Skip to the end of the demo");
    let t = 0;
    steps.forEach((step, i) => {
      later(() => {
        step._typingMs = 0;
        showStep(i, !reduceMotion);
        if (i === steps.length - 1) finish();
      }, t);
      // Typing time is only known once the step renders; estimate it up front so holds line up.
      const typing = step.ayla.type || step.deniz.type ? estimateTyping(i) : 0;
      t += (reduceMotion ? 0 : typing) + step.hold;
    });
  };

  const estimateTyping = (i) => {
    let longest = 0;
    for (const who of ["ayla", "deniz"]) {
      const state = steps[i][who];
      if (!state.type) continue;
      let d = who === "deniz" ? 350 : 0;
      for (const id of state.type) {
        const full = state.blocks.find((b) => b.id === id).text;
        const start = priorText(who, i, id);
        d += (full.length - (full.startsWith(start) ? start.length : 0)) * 45 + 250;
      }
      longest = Math.max(longest, d);
    }
    return longest;
  };

  button.addEventListener("click", () => {
    if (running) finish();
    else play();
  });

  if (reduceMotion) {
    finish();
  } else {
    showStep(0, false);
    // Start when the demo is on screen (it usually is on load).
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          later(play, 600);
        }
      },
      { threshold: 0.4 }
    );
    io.observe(demo);
  }
})();
