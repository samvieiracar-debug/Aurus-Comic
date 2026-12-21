(() => {
  "use strict";

  const cache = new Map();
  const jobs = new Map();
  const waiting = new Set();
  const batchSize = 12;
  const maxCache = 96;
  let controller = new AbortController();
  let running = 0;
  let timer;
  let pauseUntil = 0;
  let supportsBatch = true;

  function retryAfter(response) {
    const value = response.headers.get("Retry-After");
    if (!value) return 5000;
    return /^\d+$/.test(value) ? Number(value) * 1000 : Math.max(0, Date.parse(value) - Date.now()) || 5000;
  }

  function display(image, blob) {
    if (!image.isConnected) return;
    const uri = URL.createObjectURL(blob);
    function release() {
      URL.revokeObjectURL(uri);
      image.removeEventListener("load", loaded);
      image.removeEventListener("error", failed);
    }
    function loaded() { release(); }
    function failed() { release(); image.hidden = true; }
    image.addEventListener("load", loaded, { once: true });
    image.addEventListener("error", failed, { once: true });
    image.src = uri;
  }

  function finish(job, blob, signal) {
    if (signal.aborted) return;
    jobs.delete(job.url);
    if (!blob || !blob.type.startsWith("image/")) {
      for (const image of job.images) image.hidden = true;
      return;
    }
    cache.set(job.url, blob);
    if (cache.size > maxCache) cache.delete(cache.keys().next().value);
    for (const image of job.images) display(image, blob);
  }

  function defer(jobs, delay, signal) {
    if (signal.aborted) return;
    pauseUntil = Math.max(pauseUntil, Date.now() + delay);
    for (const job of jobs) {
      if (++job.attempts <= 2) waiting.add(job);
      else finish(job, null, signal);
    }
  }

  async function request(group, signal) {
    const first = group[0];
    const batch = first.id && !first.single && supportsBatch;
    const url = batch ? `/api/files/covers?ids=${group.map(job => job.id).join(",")}` : first.url;
    try {
      const response = await fetch(url, { signal, cache: "no-store" });
      if (signal.aborted) return;
      if (response.status === 429) {
        defer(group, retryAfter(response), signal);
        return;
      }
      if (response.status >= 500) {
        defer(group, 1500, signal);
        return;
      }
      if (batch && response.status === 404) {
        supportsBatch = false;
        group.forEach(job => waiting.add(job));
        return;
      }
      if (!response.ok) {
        group.forEach(job => finish(job, null, signal));
        return;
      }
      if (batch) {
        const parts = await response.formData().catch(() => null);
        if (signal.aborted) return;
        for (const job of group) {
          const blob = parts?.get(job.id);
          if (blob instanceof Blob) finish(job, blob, signal);
          else { job.single = true; waiting.add(job); }
        }
        return;
      }
      finish(first, await response.blob(), signal);
    } catch {
      defer(group, 1500, signal);
    }
  }

  function schedule() {
    if (timer || running >= 2 || !waiting.size) return;
    timer = setTimeout(() => {
      timer = null;
      if (pauseUntil > Date.now()) { schedule(); return; }
      for (const job of waiting) {
        if (![...job.images].some(image => image.isConnected)) {
          waiting.delete(job);
          jobs.delete(job.url);
        }
      }
      const first = waiting.values().next().value;
      if (!first) return;
      const group = first.id && !first.single && supportsBatch
        ? [...waiting].filter(job => job.id && !job.single).slice(0, batchSize) : [first];
      group.forEach(job => waiting.delete(job));
      const { signal } = controller;
      running++;
      void request(group, signal).finally(() => {
        if (signal.aborted) return;
        running--;
        schedule();
      });
      schedule();
    }, Math.min(2_147_483_647, Math.max(24, pauseUntil - Date.now())));
  }

  function enqueue(image) {
    const url = image.dataset.cover;
    if (cache.has(url)) {
      const blob = cache.get(url);
      cache.delete(url);
      cache.set(url, blob);
      display(image, blob);
      return;
    }
    let job = jobs.get(url);
    if (!job) {
      const id = /^\/api\/files\/(\d+)\/cover(?:\?|$)/.exec(url)?.[1];
      job = { url, id, images: new Set(), attempts: 0 };
      jobs.set(url, job);
      waiting.add(job);
    }
    job.images.add(image);
    schedule();
  }

  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      observer.unobserve(entry.target);
      if (entry.target.isConnected) enqueue(entry.target);
    }
  }, { rootMargin: "120px" });

  window.aurusCapas = {
    observe(root) {
      root.querySelectorAll("img[data-cover]:not([data-cover-observed])").forEach(image => {
        image.dataset.coverObserved = "";
        observer.observe(image);
      });
    },
    disconnect() { observer.disconnect(); },
    clear() {
      observer.disconnect();
      controller.abort();
      controller = new AbortController();
      clearTimeout(timer);
      timer = null;
      running = 0;
      pauseUntil = 0;
      supportsBatch = true;
      jobs.clear();
      waiting.clear();
      cache.clear();
    }
  };
})();
