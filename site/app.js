(() => {
  const desks = {
    dev: {
      query: "dev",
      a: { app: "VS Code", sub: "C:\\work\\spider" },
      b: {
        app: "Chrome",
        tabs: [
          { label: "GitHub", cls: "pin" },
          { label: "Docs · 3", cls: "grp-blue" },
        ],
      },
      c: { app: "Windows Terminal", sub: "2 tabs · cargo test" },
      toastTitle: "“Dev” is ready",
      toastMeta: "3 apps · retry-fix · “Fixing the retry logic”",
    },
    writing: {
      query: "wri",
      a: { app: "File Explorer", sub: "Documents\\Drafts" },
      b: {
        app: "Chrome",
        tabs: [
          { label: "Notes", cls: "pin" },
          { label: "Research · 4", cls: "grp-green" },
        ],
      },
      c: { app: "Paint", sub: "cover-sketch.png" },
      toastTitle: "“Writing” is ready",
      toastMeta: "3 apps · 2.9 s · “Paused before section 3”",
    },
    study: {
      query: "stu",
      a: { app: "Edge", sub: "Course · 5 tabs" },
      b: {
        app: "Chrome",
        tabs: [
          { label: "PDF", cls: "pin" },
          { label: "Lectures · 3", cls: "grp-purple" },
        ],
      },
      c: { app: "Windows Terminal", sub: "python · lab-04" },
      toastTitle: "“Study” is ready",
      toastMeta: "3 apps · Distractions closed · “Finish Q4”",
    },
  };

  const demo = document.querySelector(".desk-demo");
  const tabs = document.querySelectorAll(".ws-tab");
  const queryEl = document.getElementById("switcher-query");
  const winAApp = document.getElementById("win-a-app");
  const winASub = document.getElementById("win-a-sub");
  const winBApp = document.getElementById("win-b-app");
  const winBTabs = document.getElementById("win-b-tabs");
  const winCApp = document.getElementById("win-c-app");
  const winCSub = document.getElementById("win-c-sub");
  const toast = document.getElementById("ready-toast");
  const toastTitle = document.getElementById("toast-title");
  const toastMeta = document.getElementById("toast-meta");

  let pulseTimer = null;

  function setDesk(key) {
    const data = desks[key];
    if (!data || !demo) return;

    demo.dataset.desk = key;
    tabs.forEach((btn) => {
      const active = btn.dataset.target === key;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-selected", String(active));
    });

    if (queryEl) queryEl.textContent = data.query;
    if (winAApp) winAApp.textContent = data.a.app;
    if (winASub) winASub.textContent = data.a.sub;
    if (winBApp) winBApp.textContent = data.b.app;
    if (winBTabs) {
      winBTabs.innerHTML = data.b.tabs
        .map((t) => `<span class="tchip ${t.cls}">${t.label}</span>`)
        .join("");
    }
    if (winCApp) winCApp.textContent = data.c.app;
    if (winCSub) winCSub.textContent = data.c.sub;
    if (toastTitle) toastTitle.textContent = data.toastTitle;
    if (toastMeta) toastMeta.textContent = data.toastMeta;

    if (toast) {
      toast.classList.remove("pulse");
      void toast.offsetWidth;
      toast.classList.add("pulse");
      clearTimeout(pulseTimer);
      pulseTimer = setTimeout(() => toast.classList.remove("pulse"), 280);
    }
  }

  tabs.forEach((btn) => {
    btn.addEventListener("click", () => setDesk(btn.dataset.target));
  });

  document.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const tag = document.activeElement?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if (e.key === "1") setDesk("dev");
    if (e.key === "2") setDesk("writing");
    if (e.key === "3") setDesk("study");
  });

  // Copy CLI command
  const copyBtn = document.getElementById("copy-cli");
  if (copyBtn) {
    copyBtn.addEventListener("click", async () => {
      const text = copyBtn.dataset.copy || "";
      try {
        await navigator.clipboard.writeText(text);
        copyBtn.textContent = "Copied";
        setTimeout(() => {
          copyBtn.textContent = "Copy";
        }, 1600);
      } catch {
        copyBtn.textContent = "Copied";
      }
    });
  }

  // Subtle scroll reveal
  const reveals = document.querySelectorAll(".reveal");
  if ("IntersectionObserver" in window && !window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (entry.isIntersecting) {
            entry.target.classList.add("is-visible");
            observer.unobserve(entry.target);
          }
        });
      },
      { threshold: 0.12 }
    );
    reveals.forEach((el) => observer.observe(el));
  } else {
    reveals.forEach((el) => el.classList.add("is-visible"));
  }
})();
