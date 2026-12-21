(() => {
  "use strict";

  const vendor = "/static/vendor/pdfjs/";
  const rangeSize = 512 * 1024;
  const maxZoom = 4;
  const spreadGap = 6;

  async function getResponse(url, options = {}) {
    const response = await fetch(url, { cache: "no-store", ...options });
    if (response.ok) return response;
    const type = response.headers.get("Content-Type") || "";
    let detail = "";
    if (type.startsWith("application/json")) {
      detail = (await response.json().catch(() => null))?.error;
    } else if (type.startsWith("text/plain")) {
      detail = (await response.text().catch(() => "")).trim().slice(0, 250);
    }
    if (response.status === 429 && response.headers.has("Ngrok-Error-Code")) {
      detail = "O túnel do ngrok atingiu o limite de requisições. Aguarde um minuto e tente novamente.";
    }
    throw new Error(detail || "Não foi possível abrir o arquivo.");
  }

  function mount({ element, issue, userId, icons, escape, onChange, onNotice, returnHref, sourceHref, chapters = {}, sequence }) {
    const stop = new AbortController();
    const signal = stop.signal;
    const base = `/api/files/${issue.id}`;
    const pageCache = window.readingCache;
    const pendingRenders = new Set();
    const objectUrls = new Set();
    const visiblePages = new Set();
    const loadedPages = new Set();
    let cacheKey;
    let archiveRevision;
    let total = 0;
    let page = Math.max(1, issue.progress?.page || 1);
    let mode = issue.progress?.mode === "spread" ? "spread" : "single";
    let paintId = 0;
    let observer;
    let loadTask;
    let pdfDocument;
    let group;
    let pages = [];
    let lastError;
    let lockedScroll = false;
    let positionFrame;
    let zoom = 1;
    let pinch;
    let swipeStart;
    const chapterLink = (edition, label, icon, side) => {
      if (!edition) return "";
      const params = new URLSearchParams();
      if (sequence) params.set("colecao", sequence);
      if (edition.readable && edition.progress?.completed) params.set("reler", "1");
      return `<a class="button reader-chapter-${side}" href="#/${edition.readable ? "ler-arquivo" : "arquivo"}/${edition.id}${params.size ? `?${escape(params)}` : ""}">
        ${side === "previous" ? icon : ""}<span>${label}</span>${side === "next" ? icon : ""}
      </a>`;
    };
    const chapterLinks = chapterLink(chapters.previous, "Capítulo anterior", icons.back, "previous") +
      chapterLink(chapters.next, "Próximo capítulo", icons.forward, "next");

    element.innerHTML = `
      <section class="reader${chapterLinks ? " has-chapters" : ""}" aria-label="Leitor">
        <header class="reader-bar">
          <a class="button" href="${returnHref}" aria-label="Voltar para a edição">${icons.back}<span>Voltar</span></a>
          <h1 class="reader-title" title="${escape(issue.title)}">${escape(issue.title)}</h1>
          <div class="reader-toolbar" aria-label="Opções de leitura">
            <div class="mode-group" role="group" aria-label="Modo de leitura">
              <button class="icon-button" type="button" data-mode="single" title="Rolagem vertical" aria-label="Rolagem vertical">${icons.single}</button>
              <button class="icon-button" type="button" data-mode="spread" title="Páginas lado a lado" aria-label="Páginas lado a lado">${icons.spread}</button>
            </div>
            <button class="icon-button" type="button" data-reader-action="zoom" title="Ajustar zoom" aria-label="Ajustar zoom" aria-controls="reader-zoom-panel" aria-expanded="false" disabled>${icons.zoom}</button>
            <button class="icon-button" type="button" data-reader-action="light" title="Reduzir luz de fundo" aria-label="Reduzir luz de fundo" aria-pressed="false">${icons.light}</button>
            <button class="icon-button" type="button" data-reader-action="fullscreen" title="Tela cheia" aria-label="Tela cheia" aria-pressed="false"${document.fullscreenEnabled ? "" : " hidden"}>${icons.fullscreen}</button>
          </div>
          <div class="reader-zoom-panel" id="reader-zoom-panel" hidden>
            <div class="reader-zoom-heading"><label for="reader-zoom-level">Zoom da página</label><output for="reader-zoom-level" class="reader-zoom-value">100%</output></div>
            <input id="reader-zoom-level" type="range" min="100" max="${100 * maxZoom}" step="1" value="100" aria-valuetext="100%">
            <div class="reader-zoom-actions"><span>100%</span><button class="button" type="button" data-reader-action="zoom-reset">Restaurar</button><span>${100 * maxZoom}%</span></div>
          </div>
        </header>
        <div class="reader-stage" tabindex="0" role="region" aria-label="Páginas da edição" aria-busy="true"><p role="status">Abrindo edição…</p></div>
        <footer class="reader-footer" aria-label="Navegação de páginas">
          <button class="icon-button" type="button" data-reader-action="previous" title="Voltar página" aria-label="Voltar página" disabled>${icons.back}</button>
          <div class="reader-range">
            <input class="reader-progress" type="range" min="1" max="1" value="1" aria-label="Ir para a página" disabled>
            <span class="reader-counter">Carregando…</span>
          </div>
          <button class="icon-button" type="button" data-reader-action="next" title="Avançar página" aria-label="Avançar página" disabled>${icons.forward}</button>
          ${chapterLinks ? `<nav class="reader-chapters" aria-label="Navegação entre capítulos" hidden>${chapterLinks}</nav>` : ""}
        </footer>
      </section>`;

    const reader = element.querySelector(".reader");
    const stage = reader.querySelector(".reader-stage");
    const counter = reader.querySelector(".reader-counter");
    const slider = reader.querySelector(".reader-progress");
    const previous = reader.querySelector('[data-reader-action="previous"]');
    const next = reader.querySelector('[data-reader-action="next"]');
    const chapterNav = reader.querySelector(".reader-chapters");
    const zoomButton = reader.querySelector('[data-reader-action="zoom"]');
    const zoomPanel = reader.querySelector(".reader-zoom-panel");
    const zoomSlider = reader.querySelector("#reader-zoom-level");
    const zoomValue = reader.querySelector(".reader-zoom-value");

    function setButtons() {
      slider.max = Math.max(1, total);
      slider.value = page;
      slider.disabled = total < 2;
      slider.setAttribute("aria-valuetext", `Página ${page} de ${total}`);
      previous.disabled = !total || (mode === "spread" ? page <= 2 : page <= 1);
      next.disabled = !total || (mode === "spread" ? spreadStart(page) + 1 >= total : page >= total);
      zoomButton.disabled = !total;
      updateChapters();
      const start = mode === "spread" ? spreadStart(page) : page;
      const end = mode === "spread" ? Math.min(total, start + 1) : start;
      counter.textContent = total ? (start === end ? `Página ${start} de ${total}` : `Páginas ${start}–${end} de ${total}`) : "Carregando…";
      reader.querySelectorAll("[data-mode]").forEach(button => {
        button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
        button.disabled = !total;
      });
    }

    function spreadStart(value) {
      return Math.floor((value - 1) / 2) * 2 + 1;
    }

    function updateChapters() {
      if (!chapterNav) return;
      const finalPage = pages.at(-1);
      chapterNav.hidden = !total || !next.disabled || finalPage?.dataset.page !== String(total) ||
        !loadedPages.has(finalPage);
    }

    function status() {
      setButtons();
      onChange({ page, total, mode });
    }

    function archivePage(number) {
      return media(`${base}/pages/${number}`, `page:${number}`, async response => {
        const revision = response.headers.get("X-Estante-Versao");
        if (archiveRevision && revision && revision !== archiveRevision) {
          await response.body?.cancel();
          throw new Error("O arquivo foi atualizado. Abra a edição novamente.");
        }
        return response.blob();
      });
    }

    async function media(url, part, body, options) {
      const key = `${cacheKey}:${part}`;
      const stored = cacheKey ? await pageCache.get(key) : null;
      signal.throwIfAborted();
      if (stored) return stored;
      const response = await getResponse(url, { signal, ...options });
      const output = await body(response);
      signal.throwIfAborted();
      if (cacheKey) void pageCache.put(key, output instanceof ArrayBuffer ? output.slice(0) : output);
      return output;
    }

    async function openPdf() {
      const pdfjs = await import(`${vendor}pdf.min.mjs`);
      pdfjs.GlobalWorkerOptions.workerSrc = `${vendor}pdf.worker.min.mjs`;
      const url = `${base}/content`;
      const probe = await getResponse(url, { signal, headers: { Range: "bytes=0-0" } });
      const length = Number(/^bytes 0-0\/(\d+)$/.exec(probe.headers.get("Content-Range") || "")?.[1]);
      if (probe.status !== 206 || !Number.isSafeInteger(length) || length < 2) {
        await probe.body?.cancel();
        throw new Error("O servidor não forneceu acesso por partes a este PDF.");
      }
      const revisionHeader = probe.headers.get("X-Estante-Versao");
      const etag = probe.headers.get("ETag");
      const version = revisionHeader || etag || issue.version || probe.headers.get("Last-Modified");
      if (version) cacheKey = JSON.stringify([userId, issue.id, version, etag, length, "pdf"]);
      const firstByte = new Uint8Array(await probe.arrayBuffer());
      const range = new class extends pdfjs.PDFDataRangeTransport {
        requestDataRange(begin, end) {
          media(url, `bytes:${begin}-${end}`, async response => {
            if (response.status !== 206 || response.headers.get("Content-Range") !== `bytes ${begin}-${end - 1}/${length}`) {
              await response.body?.cancel();
              throw new Error("O servidor retornou um intervalo inválido.");
            }
            const currentRevision = response.headers.get("X-Estante-Versao");
            const currentEtag = response.headers.get("ETag");
            if ((revisionHeader && currentRevision && currentRevision !== revisionHeader) ||
                (etag && currentEtag && currentEtag !== etag)) {
              await response.body?.cancel();
              throw new Error("O arquivo foi atualizado. Abra a edição novamente.");
            }
            const contents = await response.arrayBuffer();
            if (contents.byteLength !== end - begin) throw new Error("O arquivo retornou um intervalo incompleto.");
            return contents;
          }, { headers: { Range: `bytes=${begin}-${end - 1}` } }).then(contents => {
            this.onDataRange(begin, new Uint8Array(contents));
          }).catch(error => {
            if (signal.aborted || lastError) return;
            lastError = error;
            void loadTask?.destroy().catch(() => {});
            showError(error);
          });
        }
      }(length, firstByte, true);
      signal.throwIfAborted();
      loadTask = pdfjs.getDocument({
        range,
        rangeChunkSize: rangeSize,
        disableStream: true,
        disableAutoFetch: true,
        cMapUrl: `${vendor}cmaps/`,
        cMapPacked: true,
        standardFontDataUrl: `${vendor}standard_fonts/`,
        wasmUrl: `${vendor}wasm/`,
        iccUrl: `${vendor}iccs/`,
        isEvalSupported: false
      });
      pdfDocument = await loadTask.promise;
      return pdfDocument.numPages;
    }

    function pageError(frame, number) {
      frame.classList.remove("pending", "loaded");
      frame.innerHTML = `<button type="button" class="button retry">Tentar página ${number} novamente</button>`;
      frame.firstElementChild.addEventListener("click", () => {
        frame.replaceChildren();
        renderPage(frame, number);
      });
    }

    function requestedPixels(frame) {
      return Math.max(1, frame.clientWidth) * Math.min(3, window.devicePixelRatio || 1);
    }

    async function renderPage(frame, number) {
      if (pinch || frame.classList.contains("pending") || frame.querySelector(".retry")) return;
      const loaded = frame.classList.contains("loaded");
      if (loaded && (!pdfDocument || Number(frame.firstElementChild.dataset.pixels) === requestedPixels(frame))) return;
      const run = paintId;
      frame.classList.add("pending");
      if (!loaded) frame.innerHTML = `<span class="page-status">Carregando página ${number}…</span>`;
      const current = () => !signal.aborted && !lastError && run === paintId && frame.isConnected;
      let rendered = false;
      try {
        let output, width, height;
        if (pdfDocument) {
          const pdfPage = await pdfDocument.getPage(number);
          if (!current()) return;
          const atOne = pdfPage.getViewport({ scale: 1 });
          const pixels = requestedPixels(frame);
          // Limita a memória do canvas sem fixar a resolução no tamanho anterior ao zoom.
          const scale = Math.min(pixels / atOne.width, 4096 / Math.max(atOne.width, atOne.height),
            Math.sqrt((8 * 1024 * 1024) / (atOne.width * atOne.height)));
          const viewport = pdfPage.getViewport({ scale });
          ({ width, height } = atOne);
          output = document.createElement("canvas");
          output.width = Math.max(1, Math.floor(viewport.width));
          output.height = Math.max(1, Math.floor(viewport.height));
          output.dataset.pixels = pixels;
          output.setAttribute("role", "img");
          output.setAttribute("aria-label", `Página ${number}`);
          const renderTask = pdfPage.render({ canvas: output, viewport });
          pendingRenders.add(renderTask);
          try {
            await renderTask.promise;
          } finally {
            pendingRenders.delete(renderTask);
          }
        } else {
          const contents = await archivePage(number);
          if (!current()) return;
          const url = URL.createObjectURL(contents);
          objectUrls.add(url);
          output = new Image();
          output.alt = `Página ${number}`;
          output.src = url;
          try {
            await output.decode();
          } finally {
            URL.revokeObjectURL(url);
            objectUrls.delete(url);
          }
          width = output.naturalWidth;
          height = output.naturalHeight;
        }
        if (!current()) return;
        frame.style.aspectRatio = `${width} / ${height}`;
        frame.classList.add("loaded");
        frame.replaceChildren(output);
        loadedPages.add(frame);
        if (number === total) updateChapters();
        rendered = true;
      } catch (error) {
        if (current() && !loaded) pageError(frame, number);
      } finally {
        frame.classList.remove("pending");
        if (rendered && current() && pdfDocument && !pinch &&
            Number(frame.firstElementChild.dataset.pixels) !== requestedPixels(frame)) {
          void renderPage(frame, number);
        }
      }
    }

    function resetPaint() {
      paintId++;
      observer?.disconnect();
      visiblePages.clear();
      loadedPages.clear();
      for (const render of pendingRenders) render.cancel();
      pendingRenders.clear();
      for (const url of objectUrls) URL.revokeObjectURL(url);
      objectUrls.clear();
    }

    function scrollToPage() {
      lockedScroll = true;
      const frame = pages[page - 1];
      if (frame) {
        const paddingTop = parseFloat(getComputedStyle(stage).paddingTop);
        stage.scrollTop += frame.getBoundingClientRect().top - stage.getBoundingClientRect().top - paddingTop;
      }
      requestAnimationFrame(() => requestAnimationFrame(() => { lockedScroll = false; }));
    }

    function layoutPages() {
      const style = getComputedStyle(stage);
      const width = Math.max(1, stage.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
      const height = Math.max(1, stage.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom));
      const count = mode === "spread" ? pages.length : 1;
      const gaps = spreadGap * (count - 1);
      const fitted = mode === "spread" ? Math.min(560, height * 2 / 3, (width - gaps) / count) : Math.min(740, width);
      const pageWidth = Math.max(1, fitted) * zoom;
      group.style.setProperty("--page-width", `${pageWidth}px`);
      group.style.setProperty("--book-width", `${pageWidth * count + gaps}px`);
      group.style.setProperty("--spread-height", `${height}px`);
      stage.classList.toggle("is-spread", mode === "spread");
      stage.classList.toggle("is-zoomed", zoom > 1);
    }

    function paintVisible() {
      for (const frame of mode === "spread" ? pages : visiblePages) {
        void renderPage(frame, Number(frame.dataset.page));
      }
    }

    function render(direction = 0) {
      resetPaint();
      setButtons();
      group = document.createElement("div");
      group.className = `reader-pages-${mode}`;
      const begin = mode === "spread" ? spreadStart(page) : 1;
      const end = mode === "spread" ? Math.min(begin + 1, total) : total;
      pages = [];
      const run = paintId;
      observer = null;
      if (mode === "single") {
        observer = new IntersectionObserver(entries => {
          if (run !== paintId) return;
          for (const entry of entries) {
            if (entry.isIntersecting) {
              visiblePages.add(entry.target);
              void renderPage(entry.target, Number(entry.target.dataset.page));
            } else {
              visiblePages.delete(entry.target);
            }
          }
        }, { root: stage, rootMargin: "220px 0px" });
      }
      for (let number = begin; number <= end; number++) {
        const frame = document.createElement("div");
        frame.className = "reader-page";
        frame.dataset.page = number;
        group.append(frame);
        pages.push(frame);
        observer?.observe(frame);
      }
      stage.setAttribute("aria-busy", "false");
      stage.replaceChildren(group);
      layoutPages();
      stage.scrollLeft = 0;
      if (mode === "spread") {
        if (direction && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
          group.animate([{ transform: "translateX(" + 18 * direction + "px)", opacity: .82 }, { transform: "none", opacity: 1 }], { duration: 160 });
        }
        stage.scrollTop = 0;
        paintVisible();
      } else {
        scrollToPage();
      }
    }

    function showError(error) {
      resetPaint();
      group = null;
      pinch = null;
      zoomButton.disabled = true;
      updateChapters();
      showZoomPanel(false);
      stage.setAttribute("aria-busy", "false");
      stage.innerHTML = `<div class="empty reader-error"><strong>Não foi possível abrir a edição</strong><p>${escape(error.message)}</p><div class="actions">
        <button class="button retry" type="button">Tentar novamente</button>
        ${sourceHref ? `<a class="button" href="${sourceHref}" target="_blank" rel="noopener noreferrer">Abrir no Google Drive</a>` : ""}
        </div></div>`;
      stage.querySelector(".retry").addEventListener("click", () => {
        stage.setAttribute("aria-busy", "true");
        stage.innerHTML = '<p role="status">Abrindo edição…</p>';
        lastError = null;
        void start();
      });
    }

    function navigate(value) {
      if (!total) return;
      const direction = Math.sign(value - page);
      page = Math.max(1, Math.min(total, value));
      status();
      if (mode === "spread") render(direction);
      else scrollToPage();
    }

    function step(amount) {
      if (mode === "spread") {
        const target = spreadStart(page) + 2 * amount;
        if (target >= 1 && target <= total) navigate(target);
      } else {
        navigate(page + amount);
      }
    }

    function watchPosition() {
      if (!group || mode !== "single" || lockedScroll || pinch || positionFrame) return;
      positionFrame = requestAnimationFrame(() => {
        positionFrame = null;
        if (!group || lockedScroll || pinch || mode !== "single") return;
        const anchor = stage.getBoundingClientRect().top + stage.clientHeight * 0.32;
        let high = pages.length - 1;
        const reachedEnd = stage.scrollTop > 0 && stage.scrollTop + stage.clientHeight >= stage.scrollHeight - 2;
        let low = reachedEnd ? high : 0;
        while (low < high) {
          const middle = Math.floor((low + high) / 2);
          if (pages[middle].getBoundingClientRect().bottom <= anchor) low = middle + 1;
          else high = middle;
        }
        if (page !== low + 1) {
          page = low + 1;
          status();
        }
        for (const frame of loadedPages) {
          if (!visiblePages.has(frame) && !frame.classList.contains("pending") &&
              Math.abs(Number(frame.dataset.page) - page) > (zoom > 1 ? 2 : 6)) {
            frame.classList.remove("loaded");
            frame.replaceChildren();
            loadedPages.delete(frame);
          }
        }
      });
    }

    function zoomAnchor({ x, y }) {
      const frame = document.elementFromPoint(x, y)?.closest(".reader-page") ||
        pages.find(candidate => Number(candidate.dataset.page) === page);
      if (!frame) return null;
      const rect = frame.getBoundingClientRect();
      return { frame, x: (x - rect.left) / rect.width, y: (y - rect.top) / rect.height };
    }

    function applyZoom(value, anchor, point) {
      const percent = Math.round(100 * Math.max(1, Math.min(maxZoom, value)));
      zoom = percent / 100;
      layoutPages();
      if (anchor?.frame.isConnected) {
        const rect = anchor.frame.getBoundingClientRect();
        stage.scrollLeft += rect.left + anchor.x * rect.width - point.x;
        stage.scrollTop += rect.top + anchor.y * rect.height - point.y;
      }
      zoomButton.classList.toggle("active", zoom > 1);
      zoomSlider.value = percent;
      zoomSlider.setAttribute("aria-valuetext", `${percent}%`);
      zoomValue.textContent = `${percent}%`;
    }

    function centerOfStage() {
      const rect = stage.getBoundingClientRect();
      return { x: rect.left + stage.clientWidth / 2, y: rect.top + stage.clientHeight / 2 };
    }

    function setZoomFromCenter(value) {
      if (!group) return;
      const point = centerOfStage();
      applyZoom(value, zoomAnchor(point), point);
    }

    function showZoomPanel(open) {
      zoomPanel.hidden = !open;
      zoomButton.setAttribute("aria-expanded", String(open));
      if (open) zoomSlider.focus({ preventScroll: true });
    }

    function movePinch(event) {
      if (!group || event.touches.length < 2) return;
      if (event.cancelable) event.preventDefault();
      swipeStart = null;
      if (event.touches.length !== 2) return;
      const a = event.touches[0];
      const b = event.touches[1];
      const point = { x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2 };
      const distance = Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
      if (!pinch) {
        pinch = { distance: Math.max(1, distance), zoom, anchor: zoomAnchor(point) };
        return;
      }
      applyZoom(pinch.zoom * distance / pinch.distance, pinch.anchor, point);
    }

    function finishPinch() {
      pinch = null;
      paintVisible();
      watchPosition();
    }

    reader.addEventListener("click", event => {
      const choice = event.target.closest("[data-mode]");
      if (choice && choice.dataset.mode !== mode && total) {
        mode = choice.dataset.mode;
        status();
        render();
      }
      const control = event.target.closest("[data-reader-action]");
      if (!zoomPanel.hidden && !zoomPanel.contains(event.target) && control !== zoomButton) showZoomPanel(false);
      if (!control) return;
      switch (control.dataset.readerAction) {
        case "previous":
          step(-1);
          break;
        case "next":
          step(1);
          break;
        case "zoom": {
          if (!group) break;
          showZoomPanel(zoomPanel.hidden);
          break;
        }
        case "zoom-reset": {
          setZoomFromCenter(1);
          paintVisible();
          break;
        }
        case "light":
          control.setAttribute("aria-pressed", String(reader.classList.toggle("low-light")));
          break;
        case "fullscreen": {
          const action = document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
          action.catch(() => onNotice("O navegador recusou a tela cheia."));
          break;
        }
      }
    }, { signal });
    document.addEventListener("fullscreenchange", () => {
      reader.querySelector('[data-reader-action="fullscreen"]').setAttribute("aria-pressed", String(Boolean(document.fullscreenElement)));
    }, { signal });
    stage.addEventListener("touchstart", event => {
      if (event.touches.length > 1) {
        movePinch(event);
      } else if (mode === "spread" && zoom === 1 && !pinch && event.touches.length === 1) {
        swipeStart = [event.touches[0].clientX, event.touches[0].clientY];
      } else {
        swipeStart = null;
      }
    }, { signal, passive: false });
    stage.addEventListener("touchmove", movePinch, { signal, passive: false });
    stage.addEventListener("touchend", event => {
      if (pinch) {
        if (event.touches.length < 2) finishPinch();
        return;
      }
      if (!swipeStart) return;
      const touch = event.changedTouches[0];
      const dx = touch.clientX - swipeStart[0];
      const dy = touch.clientY - swipeStart[1];
      swipeStart = null;
      if (Math.abs(dx) >= 55 && Math.abs(dx) > Math.abs(dy) * 1.4) step(dx < 0 ? 1 : -1);
    }, { signal, passive: true });
    stage.addEventListener("touchcancel", () => {
      swipeStart = null;
      if (pinch) finishPinch();
    }, { signal, passive: true });
    for (const eventName of ["gesturestart", "gesturechange"]) {
      stage.addEventListener(eventName, event => {
        if (group && event.cancelable) event.preventDefault();
      }, { signal, passive: false });
    }
    stage.addEventListener("scroll", watchPosition, { signal, passive: true });
    window.addEventListener("resize", () => {
      if (!group) return;
      setZoomFromCenter(zoom);
      paintVisible();
    }, { signal });
    zoomSlider.addEventListener("input", () => setZoomFromCenter(Number(zoomSlider.value) / 100), { signal });
    zoomSlider.addEventListener("change", paintVisible, { signal });
    slider.addEventListener("change", () => navigate(Number(slider.value)), { signal });
    slider.addEventListener("input", () => {
      slider.setAttribute("aria-valuetext", `Página ${slider.value} de ${total}`);
      counter.textContent = `Ir para a página ${slider.value} de ${total}`;
    }, { signal });
    window.addEventListener("keydown", event => {
      if (event.key === "Escape" && !zoomPanel.hidden) {
        showZoomPanel(false);
        zoomButton.focus({ preventScroll: true });
        return;
      }
      if (!total || event.altKey || event.ctrlKey || event.metaKey || event.target.closest("input, textarea, select, dialog")) return;
      if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
        event.preventDefault();
        step(event.key === "ArrowRight" ? 1 : -1);
      }
    }, { signal });

    async function start() {
      try {
        setButtons();
        if (loadTask) {
          await loadTask.destroy().catch(() => {});
          loadTask = null;
          pdfDocument = null;
        }
        if (issue.format.toLowerCase().replace(/^\./, "") === "pdf") {
          total = await openPdf();
        } else {
          const manifest = await (await getResponse(`${base}/pages`, { signal })).json();
          total = manifest.total;
          archiveRevision = manifest.version || issue.version;
          if (archiveRevision) cacheKey = JSON.stringify([userId, issue.id, archiveRevision, total, "archive"]);
        }
        if (signal.aborted) return;
        if (!Number.isSafeInteger(total) || total < 1) throw new Error("Nenhuma página foi encontrada no arquivo.");
        page = Math.min(page, total);
        status();
        render();
      } catch (error) {
        if (!signal.aborted && !lastError) showError(error);
      }
    }
    void start();
    return () => {
      stop.abort();
      resetPaint();
      void loadTask?.destroy().catch(() => {});
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
      if (positionFrame) cancelAnimationFrame(positionFrame);
    };
  }

  window.estanteReader = { mount };
})();
