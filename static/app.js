(() => {
  "use strict";

  const main = document.querySelector("#conteudo");
  const chrome = document.querySelector("#chrome");
  const notice = document.querySelector("#notice");
  const modal = document.querySelector("#modal");
  const collator = new Intl.Collator("pt-BR", { numeric: true, sensitivity: "base" });
  const months = new Intl.DateTimeFormat("pt-BR", { month: "short", year: "numeric", timeZone: "UTC" });
  const days = new Intl.DateTimeFormat("pt-BR", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
  const colors = ["#a95138", "#327075", "#6c4d63", "#816136", "#536a48", "#90433a"];
  const shelfObservers = new Set();
  const progressQueue = new Map();
  const dismissingProgress = new Set();
  let session;
  let catalog;
  let curated = [];
  let editorialSagas = [];
  let directories;
  let issueById = new Map();
  let reader;
  let adminFiles;
  let adminUsers;
  let syncTimer;
  let noticeTimer;
  let renderId = 0;
  let shelfId = 0;
  const tilePages = [];
  const tilesPerPage = 48;
  let signingOut = false;
  const accountChannel = "BroadcastChannel" in window ? new BroadcastChannel("estante-hq-sessao") : null;

  const iconNames = ["search", "settings", "back", "forward", "plus", "play", "heart", "check", "close",
    "folder", "single", "spread", "zoom", "light", "fullscreen"];
  const icons = Object.fromEntries(iconNames.map(name => [name,
    `<img class="ui-icon" src="/static/assets/aurus-ui-${name}.webp" alt="" aria-hidden="true">`]));
  const directoryIcons = { personagens: "herois", equipes: "equipes", arquivos: "drive" };
  const themeIcons = {
    "herois-de-rua": "herois", "alem-da-orbita": "cosmico", "quarteto-fantastico": "equipes", "terras-em-colapso": "cosmico",
    "magia-e-monstros": "sobrenatural", "realidades-paralelas": "cosmico", "nova-geracao": "herois", "wakanda": "herois",
    "simbiontes": "sobrenatural", "krakoa": "equipes", "estreias-dos-rivais": "estreias", "origens": "estreias",
    "surgimento-dos-herois": "estreias"
  };

  function categoryIcon(name = "colecoes") {
    return `<img class="category-icon" src="/static/assets/aurus-icone-${name}.webp" alt="" aria-hidden="true">`;
  }

  function escape(value) {
    return String(value ?? "").replace(/[&<>"']/g, character => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[character]);
  }

  function safeUrl(value, external = false) {
    if (!value) return "";
    try {
      const url = new URL(value, location.origin);
      return url.origin === location.origin || (external && url.protocol === "https:") ? escape(url.href) : "";
    } catch {
      return "";
    }
  }

  async function api(path, method = "GET", data, keepalive = false) {
    const response = await fetch(`/api${path}`, {
      method,
      cache: "no-store",
      keepalive,
      headers: data === undefined ? undefined : { "Content-Type": "application/json" },
      body: data === undefined ? undefined : JSON.stringify(data)
    });
    if (response.status === 204 || response.status === 202) return null;
    let results;
    try {
      results = await response.json();
    } catch {
      throw new Error("O servidor retornou uma resposta inesperada.");
    }
    if (!response.ok) {
      const error = new Error(typeof results.error === "string" ? results.error : "Não foi possível concluir a ação.");
      error.status = response.status;
      throw error;
    }
    return results;
  }

  function route() {
    if (location.hash && !location.hash.startsWith("#/")) return null;
    const [pathname, search] = location.hash.slice(2).split("?");
    try {
      return { parts: pathname.split("/").filter(Boolean).map(decodeURIComponent), params: new URLSearchParams(search) };
    } catch {
      return { parts: [], params: new URLSearchParams() };
    }
  }

  function navigate(target) {
    if (location.hash === target) void render(false);
    else location.hash = target;
  }

  function notify(message) {
    clearTimeout(noticeTimer);
    notice.textContent = message;
    notice.classList.add("visible");
    noticeTimer = setTimeout(() => notice.classList.remove("visible"), 4000);
  }

  function button(label, action, icon = "", style = "", attributes = "") {
    return `<button type="button" class="button ${style}" data-action="${action}" ${attributes}>${icon}${escape(label)}</button>`;
  }

  function openDialog(title, content) {
    if (modal.open) modal.close();
    modal.innerHTML = `<header class="modal-heading"><h2 id="modal-title">${escape(title)}</h2><button type="button" class="icon-button" data-action="close" aria-label="Fechar">${icons.close}</button></header>${content}`;
    modal.showModal();
  }

  function brand() {
    return '<img class="brand-mark" src="/static/assets/aurus-ui-brand.webp" alt="" width="46" height="46"><span>Aurus <strong>Comic</strong></span>';
  }

  function header(section) {
    const links = [
      ["", "Início", "colecoes"], ["series", "Séries", "equipes"], ["sagas", "Sagas", "sagas"],
      ["colecoes", "Coleções", "drive"], ["edicoes", "Edições", "estreias"], ["minha-estante", "Minha Estante", "herois"]
    ];
    const user = session.user;
    const initial = [...user.username.trim()][0] || "?";
    chrome.innerHTML = `<header class="site-header shell">
      <a href="#/" class="brand" aria-label="Aurus Comic, início">${brand()}</a>
      <nav class="site-nav" aria-label="Navegação principal">${links.map(([id, name, icon]) =>
        `<a href="#/${id}"${section === id ? ' aria-current="page"' : ""}>${categoryIcon(icon)}${name}</a>`).join("")}</nav>
      <div class="header-end">
        <a href="#/buscar" class="icon-button" aria-label="Buscar quadrinhos" title="Buscar">${icons.search}</a>
        <div class="account">
          <button class="account-button" type="button" data-action="account" aria-label="Opções da conta" aria-controls="account-menu" aria-expanded="false">${escape(initial)}</button>
          <div class="account-panel" id="account-menu" hidden>
            <strong>${escape(user.username)}</strong>
            ${user.role === "admin" ? `<a href="#/configuracoes">${icons.settings}Configurações</a>` : ""}
            <button type="button" data-action="logout">${icons.close}Sair</button>
          </div>
        </div>
      </div>
    </header>`;
  }

  function loading() {
    main.innerHTML = '<div class="bootstrap" role="status">Carregando…</div>';
  }

  function empty(title, text, action = "") {
    return `<div class="empty"><strong>${escape(title)}</strong>${text ? `<p>${escape(text)}</p>` : ""}${action}</div>`;
  }

  function heading(title, text = "", action = "", eyebrow = "") {
    return `<div class="heading-row"><header class="heading">${eyebrow ? `<div class="eyebrow">${escape(eyebrow)}</div>` : ""}<h1>${escape(title)}</h1>${text ? `<p>${escape(text)}</p>` : ""}</header>${action}</div>`;
  }

  function section(content) {
    return `<div class="shell workspace">${content}</div>`;
  }

  function coverPath(issue) {
    if (!issue?.cover_url) return "";
    try {
      const url = new URL(issue.cover_url, location.origin);
      if (url.origin !== location.origin) return "";
      if (issue.version) url.searchParams.set("v", issue.version);
      return escape(url.pathname + url.search);
    } catch {
      return "";
    }
  }

  function book(issue) {
    const cover = coverPath(issue);
    const number = issue.number && !issue.title.includes(`#${issue.number}`) ? issue.number : "";
    return `<div class="book" style="--cover-color:${colors[issue.id % colors.length]}">
      <div class="book-fallback" aria-hidden="true"><span class="book-fallback-title">${escape(issue.title)}</span>${number ? `<span class="book-fallback-number">#${escape(number)}</span>` : ""}</div>
      ${cover ? `<img class="cover-img" data-cover="${cover}" alt="" decoding="async">` : ""}
    </div>`;
  }

  function titleAndNumber(issue) {
    return [issue.series, issue.number ? `#${issue.number}` : ""].filter(Boolean).join(" · ");
  }

  function progressStrip(issue) {
    if (!issue.progress?.total) return "";
    const { page, total, mode } = issue.progress;
    const visiblePage = mode === "spread" ? Math.ceil(page / 2) * 2 : page;
    const percent = Math.max(0, Math.min(100, 100 * visiblePage / total));
    return `<div class="strip" role="progressbar" aria-label="Leitura" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Math.round(percent)}"><span style="width:${percent}%"></span></div>`;
  }

  function completed(progress) {
    if (!progress?.total) return false;
    const displayed = progress.mode === "spread" ? Math.ceil(progress.page / 2) * 2 : progress.page;
    return progress.completed ?? displayed >= progress.total;
  }

  function dismissButton(issue) {
    const label = `Remover ${issue.title} de Continuar lendo`;
    return `<button type="button" class="icon-button book-dismiss" data-action="dismiss-progress" data-id="${issue.id}" aria-label="${escape(label)}" title="Remover de Continuar lendo">${icons.close}</button>`;
  }

  function lamp() {
    return '<span class="book-lamp" aria-hidden="true"></span>';
  }

  function shelfFrame(title, cards, href, { reading = false, decoration = "", collection = false } = {}) {
    if (!cards) return "";
    const id = `shelf-${++shelfId}`;
    const itemLabel = collection ? "coleções" : "edições";
    return `<section class="shelf${collection ? " shelf-collections" : ""}" data-carousel${reading ? " data-reading-shelf" : ""} aria-labelledby="${id}-title">
      <div class="shelf-title"><h2 id="${id}-title">${decoration}${escape(title)}</h2>
        ${href ? `<a class="shelf-more" href="${href}">Ver tudo ${icons.forward}</a>` : ""}
        <div class="shelf-controls">
          <button class="icon-button shelf-prev" type="button" data-action="shelf-back" aria-controls="${id}" aria-label="Voltar pelas ${itemLabel} em ${escape(title)}" title="Voltar">${icons.back}<span>Anteriores</span></button>
          <button class="icon-button shelf-next" type="button" data-action="shelf-next" aria-controls="${id}" aria-label="Avançar pelas ${itemLabel} em ${escape(title)}" title="Avançar"><span>Próximas</span>${icons.forward}</button>
        </div>
      </div>
      <div class="shelf-stage">
        <div class="shelf-track" id="${id}" tabindex="0" aria-labelledby="${id}-title">${cards}</div>
      </div>
    </section>`;
  }

  function shelf(title, issues, href, reading = false, decoration = icons.single, sequence = "") {
    const suffix = sequence ? `?colecao=${encodeURIComponent(sequence)}` : "";
    const cards = issues.map(issue => `<article class="shelf-item">${lamp()}${reading ? dismissButton(issue) : ""}
            <a class="shelf-link" href="#/${reading ? "ler-arquivo" : "arquivo"}/${issue.id}${suffix}" title="${escape(issue.title)}">${book(issue)}<span class="shelf-caption">${escape(issue.title)}</span></a>
            ${reading ? progressStrip(issue) : ""}</article>`).join("");
    return shelfFrame(title, cards, href, { reading, decoration });
  }

  function formatDate(date, exact = false) {
    if (!date) return "";
    if (/^\d{4}$/.test(String(date))) return String(date);
    const parsed = new Date(/^\d{4}-\d{2}$/.test(date) ? `${date}-01` : date);
    return Number.isNaN(parsed.getTime()) ? String(date) : (exact && date.length === 10 ? days : months).format(parsed);
  }

  function hero(issue) {
    const finished = completed(issue.progress);
    const resume = issue.progress?.page > 1 && !finished;
    const details = [issue.series, issue.number ? `Edição #${issue.number}` : "", formatDate(issue.cover_date || issue.year)].filter(Boolean);
    return `<section class="hero"><div class="hero-inner shell">
      <div class="hero-copy">
        <div class="eyebrow">${details.map(item => `<span>${escape(item)}</span>`).join("")}</div>
        <h1>${escape(issue.title)}</h1>
        ${issue.description ? `<p>${escape(issue.description)}</p>` : ""}
        <div class="actions">
          ${issue.readable ? `<a href="#/ler-arquivo/${issue.id}${finished ? "?reler=1" : ""}" class="button primary">${icons.play}${finished ? "Reler edição" : resume ? "Continuar leitura" : "Ler agora"}</a>` : `<a href="#/arquivo/${issue.id}" class="button primary">Ver edição</a>`}
          ${button(issue.favorite ? "Nos favoritos" : "Favoritar", "favorite", issue.favorite ? icons.check : icons.heart, issue.favorite ? "pressed" : "", `data-id="${issue.id}" aria-pressed="${Boolean(issue.favorite)}"`)}
        </div>
      </div>
      <a href="#/arquivo/${issue.id}" class="hero-art" aria-label="Ver ${escape(issue.title)}">${lamp()}${book(issue)}</a>
    </div></section>`;
  }

  function tileCards(issues, reading = false, chronological = false, sequence = "") {
    const suffix = sequence ? `?colecao=${encodeURIComponent(sequence)}` : "";
    return issues.map(issue => {
      const date = chronological ? publicationDate(issue) : "";
      const label = chronological ? `<span class="publication-date">${date ?
        `<time datetime="${date}">${escape(formatDate(date))}</time>${!issue.release_date_source || issue.release_date_source === "cover" ? " · data de capa" : ""}` : "Sem data confirmada"}</span>` : "";
      const link = `<a class="tile" href="#/${reading ? "ler-arquivo" : "arquivo"}/${issue.id}${suffix}">${book(issue)}${progressStrip(issue)}
      <div class="tile-description"><strong>${escape(issue.title)}</strong>${titleAndNumber(issue) ? `<span>${escape(titleAndNumber(issue))}</span>` : ""}${label}</div>
    </a>`;
      return reading ? `<article class="reading-tile">${link}${dismissButton(issue)}</article>` : link;
    }).join("");
  }

  function paginatedGrid(items, cards, grid, message) {
    if (!items.length) return empty(message, "");
    if (items.length <= tilesPerPage) return `<div class="${grid}">${cards(items)}</div>`;
    const index = tilePages.push({ items, cards, offset: tilesPerPage }) - 1;
    return `<div data-tile-page><div class="${grid}" data-paged-grid>${cards(items.slice(0, tilesPerPage))}</div>
      <div class="actions">${button("Mostrar mais", "tiles-next", "", "", `data-id="${index}"`)}</div></div>`;
  }

  function tiles(issues, message = "Nenhuma edição encontrada.", reading = false) {
    return paginatedGrid(issues, items => tileCards(items, reading), "tiles", message);
  }

  function chronologicalTiles(issues) {
    return paginatedGrid(issues.slice().sort(publicationOrder), items => tileCards(items, false, true), "tiles", "Nenhuma edição encontrada.");
  }

  function recent() {
    return catalog.issues.filter(issue => issue.progress?.total > 0 && !completed(issue.progress) && !issue.progress.dismissed).sort((a, b) =>
      String(b.progress.updated_at || "").localeCompare(String(a.progress.updated_at || "")));
  }

  function representative(issues) {
    const illustrated = issues.filter(issue => issue.cover_url);
    return illustrated.find(issue => /^0*1$/.test(issue.number || "")) || illustrated[0] || issues[0];
  }

  function framedCards(entries, room = false) {
    return entries.map(({ title, href, issues, subtitle, icon, id, kind }) => {
      const featured = representative(issues);
      const cover = coverPath(featured);
      const decoration = categoryIcon(icon || themeIcons[id] || (kind ? "sagas" : "colecoes"));
      const illustration = featured ? book(featured) : decoration;
      return `<a class="group-card${room ? " shelf-item" : ""}" href="${href}">
        ${room ? lamp() : ""}
        <div class="group-art" aria-hidden="true">
          ${cover && !room ? `<img class="group-backdrop cover-img" data-cover="${cover}" alt="" decoding="async">` : ""}
          ${room ? illustration : `<div class="book-frame">${illustration}</div>`}
        </div>
        <div class="group-copy">${room ? "" : decoration}<div><strong>${escape(title)}</strong><span>${escape(subtitle || editionCount(issues.length))}</span></div>${icons.forward}</div>
      </a>`;
    }).join("");
  }

  function editionCount(length) {
    return `${length.toLocaleString("pt-BR")} ${length === 1 ? "edição" : "edições"}`;
  }

  function curatedHref(group, list) {
    return `#/colecoes/${encodeURIComponent(group.id)}${list ? `/${encodeURIComponent(list.id)}` : ""}`;
  }

  function directoryHref(directory, group) {
    return `#/colecoes/${directory}${group ? `/${encodeURIComponent(group.id)}` : ""}`;
  }

  function directoryCards(groups, directory, pathLabel = false) {
    return groups.map(group => ({ title: pathLabel ? group.label : group.title, href: directoryHref(directory, group), issues: group.issues, icon: directoryIcons[directory] }));
  }

  function savedLists() {
    return catalog.lists.map(list => ({
      title: list.name,
      href: `#/minha-estante/listas/${list.id}`,
      issues: list.file_ids.map(id => issueById.get(id)).filter(Boolean)
    }));
  }

  function collectionSection(title, entries, icon = "colecoes", href = "") {
    if (!entries.length) return "";
    const decoration = categoryIcon(icon);
    if (href) return shelfFrame(title, framedCards(entries, true), href, { decoration, collection: true });
    return `<section class="collection-section"><div class="shelf-title"><h2>${decoration}${escape(title)}</h2></div>
      <div class="group-grid">${framedCards(entries)}</div>
    </section>`;
  }

  function home() {
    const issues = catalog.issues;
    if (!issues.length) {
      const admin = session.user.role === "admin";
      const denied = !admin && !session.user.catalog_access;
      let message = denied ? "Após a aprovação do administrador, as edições aparecerão aqui." :
        "Os arquivos das pastas do Drive aparecerão aqui após a sincronização.";
      let action = "";
      if (admin) {
        action = '<a class="button primary" href="#/configuracoes">Abrir configurações</a>';
        if (catalog.sync?.state === "error") {
          message = catalog.sync.error || "A sincronização do Google Drive falhou.";
        } else if (!catalog.drive_configured) {
          message = "Informe as pastas do acervo e configure a conexão com o Google Drive.";
          action = '<a class="button primary" href="#/configuracoes">Configurar Google Drive</a>';
        } else if (catalog.sync?.state === "running") {
          message = "A estante está importando os arquivos das pastas configuradas.";
        } else {
          message = "Nenhum arquivo foi importado do Google Drive. Abra as configurações para sincronizar.";
        }
      }
      return `<section class="hero empty-hero"><div class="hero-inner shell"><div>
        ${heading("Biblioteca")}
        ${empty(denied ? "Aguardando acesso ao catálogo" : "O catálogo está vazio", message, action)}
      </div></div></section>`;
    }
    const reading = recent();
    const withCover = issues.filter(issue => issue.cover_url);
    const feature = reading.find(issue => issue.readable) || withCover.find(issue => issue.readable) ||
      issues.find(issue => issue.readable) || issues[0];
    const library = withCover.slice(0, 28);
    if (library.length < 28) library.push(...issues.filter(issue => !issue.cover_url).slice(0, 28 - library.length));
    const favorites = issues.filter(issue => issue.favorite);
    const origins = curated.find(group => group.id === "origens");
    const secretWars = editorialSagas.find(group => group.id === "preparacao-guerras-secretas");
    const debuts = curated.find(group => group.id === "surgimento-dos-herois");
    const featuredThemes = ["herois-de-rua", "alem-da-orbita", "quarteto-fantastico", "terras-em-colapso"];
    const themes = featuredThemes.map(id => curated.find(group => group.id === id)).filter(Boolean);
    const extraThemes = curated.filter(group => group !== origins && group !== debuts && !featuredThemes.includes(group.id));
    const characters = directories ? [...directories.personagens.inicio.children]
      .sort((a, b) => b.issues.length - a.issues.length || collator.compare(a.title, b.title)).slice(0, 8) : [];
    return `<div class="library-room">${hero(feature)}<div class="shelves shell">
      ${shelf("Continuar lendo", reading.slice(0, 21), "#/minha-estante/continuar", true, icons.play)}
      ${secretWars ? shelf(secretWars.title, secretWars.issues, curatedHref(secretWars), false, categoryIcon("sagas"), secretWars.id) : ""}
      ${collectionSection("Coleções do Drive", directoryCards(directories?.destaques || [], "arquivos", true), "drive", directoryHref("arquivos"))}
      ${collectionSection("Personagens", directoryCards(characters, "personagens"), "herois", directoryHref("personagens"))}
      ${debuts ? shelf(debuts.title, debuts.featured, curatedHref(debuts), false, categoryIcon("estreias")) : ""}
      ${collectionSection("Sagas e fases editoriais", editorialSagas.filter(group => group !== secretWars).slice(0, 6).map(group => ({ ...group, href: curatedHref(group) })), "sagas", "#/sagas")}
      ${collectionSection("Coleções temáticas", extraThemes.map(group => ({ ...group, href: curatedHref(group) })), "colecoes", "#/colecoes")}
      ${themes.map(group => shelf(group.title, (group.featured || group.issues).slice(0, 21), curatedHref(group), false, categoryIcon(themeIcons[group.id]))).join("")}
      ${origins ? collectionSection("Histórias de origem", origins.lists.slice(0, 6).map(list => ({ ...list, href: curatedHref(origins, list) })), "estreias", curatedHref(origins)) : ""}
      ${collectionSection("Minhas listas", savedLists().slice(0, 6), "colecoes", "#/minha-estante/listas")}
      ${shelf("Edições da biblioteca", library, "#/edicoes")}
      ${shelf("Favoritos", favorites.slice(0, 21), "#/minha-estante/favoritos", false, icons.heart)}
    </div></div>`;
  }

  function issueOrder(a, b) {
    return collator.compare(a.series, b.series) || collator.compare(a.number, b.number) || collator.compare(a.title, b.title);
  }

  function publicationDate(issue) {
    return [issue.release_date, issue.cover_date].find(date => typeof date === "string" &&
      /^\d{4}(?:-(?:0[1-9]|1[0-2])(?:-(?:0[1-9]|[12]\d|3[01]))?)?$/.test(date)) || "";
  }

  function publicationOrder(a, b) {
    const first = publicationDate(a);
    const second = publicationDate(b);
    if (first !== second) return (first || "9999-12-32").localeCompare(second || "9999-12-32");
    return collator.compare(a.release_number || "", b.release_number || "") || a.id - b.id;
  }

  function chapterNumber(value) {
    const match = /^0*(\d+(?:\.\d+)?[a-z]?)(?:\s*\(\d+\))?$/i.exec(value?.trim());
    return match?.[1].toLowerCase();
  }

  function chapterNeighbors(issue, sequence) {
    if (sequence) {
      const at = sequence.issues.findIndex(item => item.id === issue.id);
      return { previous: sequence.issues[at - 1], next: sequence.issues[at + 1] };
    }
    const seriesId = issue.release_series_id;
    const local = catalog.issues.filter(candidate => candidate.folder === issue.folder && candidate.series === issue.series);
    const volumes = new Set(local.map(member => member.release_series_id).filter(Boolean));
    const canUseFolder = issue.folder?.includes(" / ") && volumes.size <= 1;
    const localIds = new Set(canUseFolder ? local.map(member => member.id) : []);
    const members = seriesId ? catalog.issues.filter(candidate => candidate.release_series_id === seriesId ||
      (!candidate.release_series_id && localIds.has(candidate.id))) : canUseFolder ? local : [];
    const numberOf = candidate => chapterNumber(candidate.release_number) ?? chapterNumber(candidate.number);
    const current = numberOf(issue);
    if (current == null) return {};

    const chapters = new Map();
    for (const candidate of members) {
      const number = numberOf(candidate);
      if (number == null || number === current) continue;
      const other = chapters.get(number);
      if (!other || (candidate.folder === issue.folder && other.folder !== issue.folder) ||
          (candidate.folder === other.folder && candidate.readable && !other.readable)) {
        chapters.set(number, candidate);
      }
    }
    chapters.set(current, issue);
    const ordered = [...chapters.entries()];
    const chronological = seriesId && ordered.every(([, candidate]) => publicationDate(candidate));
    ordered.sort(([a, first], [b, second]) =>
      (chronological ? publicationDate(first).localeCompare(publicationDate(second)) : 0) ||
      collator.compare(a, b));
    const index = ordered.findIndex(([number]) => number === current);
    return { previous: ordered[index - 1]?.[1], next: ordered[index + 1]?.[1] };
  }

  function fold(value) {
    return value.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
  }

  function groupPage(kind, name, params) {
    const label = kind === "series" ? "Séries" : "Sagas";
    const key = kind === "series" ? "series" : "saga";
    if (name) {
      const filtered = catalog.issues.filter(issue => issue[key] === name);
      return section(`<a class="back-link" href="#/${kind}">${icons.back}${label}</a>${heading(name)}${chronologicalTiles(filtered)}`);
    }
    const groups = new Map();
    for (const issue of catalog.issues) {
      const value = issue[key];
      if (!value) continue;
      if (!groups.has(value)) groups.set(value, []);
      groups.get(value).push(issue);
    }
    if (!groups.size && (kind !== "sagas" || !editorialSagas.length)) {
      return section(heading(label) + empty(`Ainda não há ${label.toLowerCase()}.`, kind === "sagas" ? "As edições agrupadas em sagas aparecem aqui." : ""));
    }
    const query = (params.get("q") || "").trim();
    const term = fold(query);
    const entries = [...groups].filter(([value]) => fold(value).includes(term))
      .sort(([a], [b]) => collator.compare(a, b))
      .map(([title, issues]) => ({ title, issues, icon: kind === "sagas" ? "sagas" : "colecoes", href: `#/${kind}/${encodeURIComponent(title)}` }));
    const verified = kind === "sagas" ? editorialSagas.filter(group => fold(`${group.title} ${group.summary}`).includes(term)) : [];
    return section(heading(label, `${entries.length.toLocaleString("pt-BR")} ${entries.length === 1 ? label === "Séries" ? "série" : "saga" : label.toLowerCase()}`) +
      `<form class="search-form" data-form="group-filter" data-kind="${kind}">
        <div class="field"><label for="group-query">Buscar ${label.toLowerCase()}</label><input id="group-query" name="q" value="${escape(query)}" type="search" maxlength="150"></div>
        <button type="submit" class="button">${icons.search}Buscar</button>
       </form>` +
       collectionSection("Sagas e fases editoriais", verified.map(group => ({ ...group, href: curatedHref(group),
         subtitle: `${group.kind === "fase" ? "Fase" : "Arco"} · ${editionCount(group.issues.length)}` })), "sagas") +
       `<div class="workspace-section">${verified.length ? '<h2 class="section-title">Sagas organizadas no acervo</h2>' : ""}
         ${paginatedGrid(entries, framedCards, "group-grid", `Nenhum resultado em ${label.toLowerCase()}.`)}</div>`);
  }

  function directoryPage(kind, id, params) {
    const titles = { personagens: "Personagens", equipes: "Equipes", arquivos: "Coleções do Drive" };
    const title = titles[kind];
    if (!directories) return section(heading(title) + empty("Nenhuma pasta disponível.", ""));
    const tree = kind === "personagens" ? directories.personagens : directories.acervo;
    const roots = kind === "equipes" ? directories.equipes : tree.inicio.children;
    if (id) {
      const group = tree.grupos.get(id);
      if (!group || (kind === "equipes" && !roots.some(root => root.id === id.split("~")[0]))) {
        return section(empty("Coleção não encontrada.", "", `<a class="button" href="${directoryHref(kind)}">Voltar para ${title}</a>`));
      }
      const parent = tree.grupos.get(group.parentId);
      const children = directoryCards(group.children, kind).map(entry => {
        const dates = entry.issues.map(publicationDate).filter(Boolean).sort();
        const firstDate = dates[0];
        return { ...entry, firstDate, subtitle: firstDate ? `${firstDate.slice(0, 4)} · ${editionCount(entry.issues.length)}` : "" };
      }).sort((a, b) => (a.firstDate || "9999-12-32").localeCompare(b.firstDate || "9999-12-32"));
      const phases = children.length ? `<details class="archive-folders workspace-section"${children.length <= 8 ? " open" : ""}>
        <summary>${icons.folder}Pastas da coleção <span>${children.length.toLocaleString("pt-BR")}</span></summary>
        ${paginatedGrid(children, framedCards, "group-grid", "Nenhuma pasta disponível.")}
      </details>` : "";
      return section(`<a class="back-link" href="${directoryHref(kind, parent)}">${icons.back}${escape(parent?.title || title)}</a>
        ${heading(group.title, editionCount(group.issues.length))}${phases}<section class="workspace-section">
        ${children.length ? '<h2 class="section-title">Todas as edições</h2>' : ""}${chronologicalTiles(group.issues)}</section>`);
    }
    const query = (params.get("q") || "").trim();
    const words = fold(query).match(/[a-z0-9]+/g) || [];
    const groups = words.length && kind === "arquivos" ? [...tree.grupos.values()] : roots;
    const matches = words.length ? groups.filter(group => {
      const haystack = fold(group.path.join(" ")).replace(/[^a-z0-9]+/g, " ");
      return words.every(word => haystack.includes(word));
    }).sort((a, b) => a.path.length - b.path.length || collator.compare(a.label, b.label)) : groups;
    const featured = !query && kind === "arquivos" ? collectionSection("Em destaque", directoryCards(directories.destaques, kind, true), "drive") : "";
    return section(`<a class="back-link" href="#/colecoes">${icons.back}Coleções</a>${heading(title)}
      <form class="search-form" data-form="directory-filter" data-kind="${kind}">
        <div class="field"><label for="directory-query">${kind === "personagens" ? "Buscar personagem" : kind === "equipes" ? "Buscar equipe" : "Buscar coleção ou pasta"}</label>
        <input id="directory-query" name="q" type="search" value="${escape(query)}" maxlength="150"></div>
        <button class="button" type="submit">${icons.search}Buscar</button>
      </form>${featured}<div class="workspace-section">
      ${paginatedGrid(directoryCards(matches, kind, true), framedCards, "group-grid", "Nenhuma pasta encontrada.")}</div>`);
  }

  function curatedPage(groupId, listId, params) {
    if (["personagens", "equipes", "arquivos"].includes(groupId)) return directoryPage(groupId, listId, params);
    if (groupId === "guerras-secretas") return directoryPage("arquivos", "guerras-secretas", params);
    if (!groupId) {
      const entries = curated.map(group => ({ ...group, href: curatedHref(group) }));
      const sections = directories ? [
        { title: "Personagens", icon: "herois", href: directoryHref("personagens"), issues: directories.personagens.inicio.issues, subtitle: `${directories.personagens.inicio.children.length} coleções por personagem` },
        { title: "Equipes", icon: "equipes", href: directoryHref("equipes"), issues: directories.equipes.flatMap(item => item.issues), subtitle: `${directories.equipes.length} coleções por equipe` },
        { title: "Coleções do Drive", icon: "drive", href: directoryHref("arquivos"), issues: directories.destaques.flatMap(item => item.issues), subtitle: "A organização original das pastas" }
      ].filter(item => item.issues.length) : [];
      return section(heading("Coleções") + (sections.length ? `<div class="group-grid">${framedCards(sections)}</div>` : "") +
        `<section class="workspace-section"><h2 class="section-title">Seleções de leitura</h2>${paginatedGrid(entries, framedCards, "group-grid", "Ainda não há coleções disponíveis.")}</section>`);
    }
    const group = [...curated, ...editorialSagas].find(item => item.id === groupId);
    if (!group) return section(empty("Coleção não encontrada.", "", '<a class="button" href="#/colecoes">Ver coleções</a>'));
    if (listId) {
      const list = group.lists.find(item => item.id === listId);
      const source = safeUrl(list?.source, true);
      return section(`<a class="back-link" href="${curatedHref(group)}">${icons.back}${escape(group.title)}</a>` +
        (list ? heading(list.title, list.summary || editionCount(list.issues.length),
          source ? `<a class="button" href="${source}" target="_blank" rel="noopener noreferrer">Referência editorial</a>` : "") + chronologicalTiles(list.issues) : empty("Lista não encontrada.", "")));
    }
    const lists = group.lists.map(list => ({ ...list, href: curatedHref(group, list) }));
    const reference = safeUrl(group.source, true);
    const availability = group.expected && group.expected > group.issues.length ?
      `${group.issues.length} de ${group.expected} edições no acervo` : editionCount(group.issues.length);
    return section(`<a class="back-link" href="#/${group.kind ? "sagas" : "colecoes"}">${icons.back}${group.kind ? "Sagas" : "Coleções"}</a>${heading(group.title, [group.summary, availability].filter(Boolean).join(" · "),
      reference ? `<a class="button" href="${reference}" target="_blank" rel="noopener noreferrer">Referência editorial</a>` : "")}
      ${lists.length ? `<div class="workspace-section">${paginatedGrid(lists, framedCards, "group-grid", "Nenhuma lista encontrada.")}</div>` : ""}
      ${group.id === "origens" && lists.length ? "" : `<section class="workspace-section">${lists.length ? '<h2 class="section-title">Todas as edições</h2>' : ""}${
        group.ordemDeLeitura ? paginatedGrid(group.issues, items => tileCards(items, false, false, group.id), "tiles", "Nenhuma edição encontrada.") : chronologicalTiles(group.issues)
      }</section>`}`);
  }

  function editionList(params) {
    const selectedSeries = params?.get("serie") || "";
    const all = catalog.issues.slice().sort(issueOrder);
    const series = [...new Set(all.map(issue => issue.series).filter(Boolean))];
    const visible = selectedSeries ? all.filter(issue => issue.series === selectedSeries) : all;
    return section(heading("Edições", `${visible.length.toLocaleString("pt-BR")} arquivos`) + (series.length > 1 ? `<form class="search-form" data-form="edition-filter">
      <div class="field"><label for="edition-series">Série</label><select id="edition-series" name="serie"><option value="">Todas as séries</option>
      ${series.map(name => `<option${name === selectedSeries ? " selected" : ""}>${escape(name)}</option>`).join("")}</select></div>
      <button type="submit" class="button">Filtrar</button>
      </form>` : "") + (selectedSeries ? chronologicalTiles(visible) : tiles(visible)));
  }

  function personalShelf(subsection, id) {
    const personal = [
      ["", "Visão geral", icons.single], ["continuar", "Continuar lendo", icons.play], ["favoritos", "Favoritos", icons.heart], ["listas", "Minhas listas", icons.folder]
    ];
    const favorites = catalog.issues.filter(issue => issue.favorite);
    const reading = recent();
    const list = catalog.lists.find(entry => String(entry.id) === id);
    const display = `<nav class="secondary-nav" aria-label="Minha Estante">${personal.map(([slug, name, icon]) =>
      `<a href="#/minha-estante${slug ? `/${slug}` : ""}"${(subsection || "") === slug ? ' aria-current="page"' : ""}>${icon}${name}</a>`).join("")}</nav>`;
    let content;
    if (subsection === "continuar") content = tiles(reading, "Nenhuma leitura em andamento.", true);
    else if (subsection === "favoritos") content = tiles(favorites, "Nenhuma edição favorita.");
    else if (subsection === "listas" && id) {
      content = list ? `<div class="heading-row"><h2 class="section-title">${escape(list.name)}</h2>
        <div class="actions">${button("Exportar JSON", "export-list", "", "", `data-id="${list.id}"`)}
        ${button("Excluir lista", "delete-list", "", "danger", `data-id="${list.id}"`)}</div></div>
        ${tiles(list.file_ids.map(fileId => issueById.get(fileId)).filter(Boolean), "Esta lista ainda está vazia.")}` :
        empty("Lista não encontrada.", "");
    } else if (subsection === "listas") {
      content = catalog.lists.length ? paginatedGrid(savedLists(), framedCards, "group-grid", "Você ainda não tem listas.") :
        empty("Você ainda não tem listas.", "Crie uma lista e use o botão Adicionar à lista na edição.");
    } else {
      content = `<section class="workspace-section"><h2 class="section-title">Continuar lendo</h2>${tiles(reading.slice(0, 6), "Nenhuma leitura em andamento.", true)}</section>
        <section class="workspace-section"><h2 class="section-title">Favoritos</h2>${tiles(favorites.slice(0, 6), "Nenhuma edição favorita.")}</section>`;
    }
    return section(heading("Minha Estante", "", `<div class="actions">${button("Importar JSON", "import-list")}${button("Nova lista", "new-list", icons.plus)}</div>`) + display + content);
  }

  function editionMetadata(issue, result, { loading = false, checked = false } = {}) {
    const detail = result?.details;
    const date = publicationDate({ release_date: detail?.release_date }) || publicationDate(issue);
    const onSale = (detail?.release_date_source || issue.release_date_source) === "on_sale";
    const description = issue.description?.trim() || detail?.description;
    const source = safeUrl(result?.gcd_url, true);
    const credit = (label, list) => `<div><dt>${label}</dt><dd>${escape(list?.join(", ") || (loading ? "Carregando…" : "Créditos não cadastrados"))}</dd></div>`;
    const incomplete = !description || !detail?.writers?.length || !detail?.artists?.length;
    return `<dl class="edition-credits">
      ${credit("Roteiro", detail?.writers)}${credit("Arte", detail?.artists)}
      <div><dt>${onSale ? "Lançamento" : "Publicação"}</dt><dd>${date ?
        `<time datetime="${date}">${escape(formatDate(date, true))}</time>${onSale ? "" : " · data de capa"}` : "Data não cadastrada"}</dd></div>
    </dl>
    ${description ? `<h2>Sinopse</h2>${description.split(/\n\s*\n/).map(paragraph => `<p>${escape(paragraph)}</p>`).join("")}` :
      `${detail?.stories?.length ? `<h2>Histórias nesta edição</h2><ul>${detail.stories.map(story => `<li>${escape(story)}</li>`).join("")}</ul>` : ""}
       ${loading ? '<p>Carregando a ficha editorial…</p>' : '<p>Sinopse não cadastrada.</p>'}`}
    ${source && incomplete && !checked ? button("Completar ficha no GCD", "edition-lookup", icons.search, "", `data-id="${issue.id}"`) : ""}
    ${source ? `<details class="foot"><summary>Fonte da ficha</summary><a href="${source}" target="_blank" rel="noopener noreferrer">Grand Comics Database · CC BY-SA 4.0</a>
      ${detail?.source === "gcdata" ? '<a href="https://gcdata.org/explore/" target="_blank" rel="noopener noreferrer">Grand Comics Data Analytics</a>' : ""}</details>` : ""}`;
  }

  async function loadEditionMetadata(issue, panel, online = false) {
    const result = await api(`/files/${issue.id}/metadata${online ? "?online=true" : ""}`);
    if (panel.isConnected && issueById.get(issue.id) === issue) {
      panel.innerHTML = editionMetadata(issue, result, { checked: online });
    }
  }

  function edition(issue, sequence) {
    if (!issue) return section(empty("Edição não encontrada.", "", '<a href="#/edicoes" class="button">Ver edições</a>'));
    const source = safeUrl(issue.metadata_url, true);
    const gcd = safeUrl(issue.gcd_url, true);
    const coverSource = safeUrl(issue.cover_source_url, true);
    const drive = safeUrl(issue.source_url, true);
    const finished = completed(issue.progress);
    const readingParams = new URLSearchParams();
    if (finished) readingParams.set("reler", "1");
    if (sequence) readingParams.set("colecao", sequence.id);
    const provider = { gcd: "Grand Comics Database", "gcd-local": "Grand Comics Database", "open-library": "Open Library", metron: "Metron", comicinfo: "ComicInfo", metroninfo: "MetronInfo" }[issue.metadata_source] || "";
    const metadata = [
      issue.series ? `<a href="#/series/${encodeURIComponent(issue.series)}">${escape(issue.series)}</a>` : "",
      issue.number ? `Edição #${escape(issue.number)}` : "",
      escape(issue.format?.toUpperCase())
    ].filter(Boolean);
    return section(`<a class="back-link" href="${sequence ? curatedHref(sequence) : "#/edicoes"}">${icons.back}${escape(sequence?.title || "Edições")}</a><article class="details">${book(issue)}
      <div class="heading">
        <div class="eyebrow">${metadata.map(value => `<span>${value}</span>`).join("")}</div>
        <h1>${escape(issue.title)}</h1>
        ${issue.saga ? `<p><a href="#/sagas/${encodeURIComponent(issue.saga)}">${escape(issue.saga)} ${icons.forward}</a></p>` : ""}
        <div class="actions">
          ${issue.readable ? `<a class="button primary" href="#/ler-arquivo/${issue.id}${readingParams.size ? `?${escape(readingParams)}` : ""}">${icons.play}${finished ? "Reler edição" : issue.progress?.page > 1 ? "Continuar leitura" : "Ler agora"}</a>` : drive ? `<a class="button primary" href="${drive}" target="_blank" rel="noopener noreferrer">Abrir no Google Drive</a>` : `<span class="tag">Arquivo indisponível para leitura</span>`}
          ${button(issue.favorite ? "Nos favoritos" : "Favoritar", "favorite", issue.favorite ? icons.check : icons.heart, issue.favorite ? "pressed" : "", `data-id="${issue.id}" aria-pressed="${Boolean(issue.favorite)}"`)}
          ${button("Adicionar à lista", "add-list", icons.plus, "", `data-id="${issue.id}"`)}
        </div>
        ${finished ? `<p class="position read-completed">${icons.check}Leitura concluída</p>` : issue.progress?.total ? `${progressStrip(issue)}<div class="position">Página ${issue.progress.page} de ${issue.progress.total}</div>` : ""}
        <section class="edition-metadata" data-edition-metadata aria-live="polite">${editionMetadata(issue, null, { loading: Boolean(issue.release_gcd_id) })}</section>
        ${source || gcd || coverSource ? `<details class="foot"><summary>${source || gcd ? "Fontes da edição" : "Fonte da capa"}</summary>
          ${source || gcd ? `<a href="${source || gcd}" target="_blank" rel="noopener noreferrer">${escape(provider || "Grand Comics Database")}</a>` : ""}
          ${coverSource && coverSource !== (source || gcd) ? `<a href="${coverSource}" target="_blank" rel="noopener noreferrer">${issue.cover_from_file ? "Capa do arquivo no Drive" : "Capa via Grand Comics Database"}</a>` : ""}
        </details>` : ""}
      </div>
    </article>`);
  }

  function normalize(value) {
    return String(value ?? "").normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
  }

  function search(params) {
    const query = params.get("q") || "";
    const terms = normalize(query).trim().split(/\s+/).filter(Boolean);
    const found = terms.length ? catalog.issues.filter(issue => {
      const text = normalize([issue.title, issue.series, issue.saga, issue.number, issue.filename, issue.folder, issue.description].join(" "));
      return terms.every(term => text.includes(term.replace(/^#/, "")));
    }) : [];
    return section(heading("Buscar") + `<form class="search-form" data-form="catalog-search">
      <div class="field"><label for="query">Título, série, saga ou número</label>
        <input id="query" name="q" type="search" maxlength="150" value="${escape(query)}"></div>
      <button type="submit" class="button primary">${icons.search}Buscar</button></form>` +
      (terms.length ? tiles(found, "Nenhuma edição corresponde à busca.") : ""));
  }

  function login() {
    chrome.replaceChildren();
    main.innerHTML = `<section class="login"><div class="login-card">
      <div class="brand">${brand()}</div><h1>Entrar na biblioteca</h1>
      <form class="form" data-form="login">
        <div class="field"><label for="login-user">Usuário</label><input id="login-user" name="username" autocomplete="username" required maxlength="64"></div>
        <div class="field"><label for="login-password">Senha</label><input id="login-password" type="password" name="password" autocomplete="current-password" required></div>
        <button type="submit" class="button primary">Entrar</button>
        <p class="form-error" role="alert"></p>
      </form>
    </div></section>`;
  }

  function syncStatus() {
    const sync = catalog.sync || {};
    if (!catalog.drive_configured) return "Pasta do Drive ainda não configurada no servidor.";
    if (sync.state === "running") {
      const arquivos = (sync.progress?.arquivos || 0).toLocaleString("pt-BR");
      const pastas = (sync.progress?.pastas || 0).toLocaleString("pt-BR");
      return arquivos + " arquivos encontrados em " + pastas + " pastas até agora.";
    }
    if (sync.state === "error") return sync.error || "A última sincronização falhou.";
    if (sync.last_success) return `Última sincronização ${new Date(sync.last_success).toLocaleString("pt-BR")}`;
    return "Pasta do Drive conectada.";
  }

  function syncPanel() {
    const rodando = catalog.sync?.state === "running";
    const tituloConexao = catalog.drive_configured ? "Trocar chave de API" : "Conectar por chave de API";
    return `<section class="panel">
      <h2 class="section-title">Google Drive</h2>
      <div class="admin-summary"><p data-sync-status role="status">${escape(syncStatus())}${catalog.sync?.progress?.ignoradas && !rodando ? " · Pastas sem acesso: " + catalog.sync.progress.ignoradas.toLocaleString("pt-BR") : ""}</p>${button("Sincronizar arquivos", "sync", "", "", catalog.drive_configured && !rodando ? "" : "disabled")}</div>
      <details${catalog.drive_configured ? "" : " open"}>
        <summary>${tituloConexao}</summary>
        <p>Crie uma chave no <a href="https://console.cloud.google.com/apis/credentials" target="_blank" rel="noopener noreferrer">Google Cloud</a> com a Drive API ativada.</p>
        ${catalog.drive_key_from_env ? "<p>Este servidor está usando uma credencial definida no ambiente.</p>" : `<form class="form" data-form="drive-key">
          <div class="field"><label for="drive-api-key">Chave de API do Google Drive</label><input id="drive-api-key" name="api_key" type="password" required autocomplete="off" spellcheck="false" maxlength="160"></div>
          <div class="actions"><button type="submit" class="button primary"${rodando ? " disabled" : ""}>Validar e conectar</button></div>
          <p class="form-error" role="alert"></p>
        </form>`}
      </details>
      <p>O Drive fornece os arquivos de leitura. Vincule cada arquivo ao registro de uma edição para mostrar seus metadados na biblioteca.</p>
    </section>`;
  }

  function humanSize(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return "";
    return bytes >= 1024 * 1024 ? `${(bytes / (1024 * 1024)).toLocaleString("pt-BR", { maximumFractionDigits: 1 })} MB` : `${Math.ceil(bytes / 1024)} KB`;
  }

  function fileParams(params, replacement = {}) {
    const query = new URLSearchParams();
    const { q, state, page } = { q: params.get("q"), state: params.get("state"), page: params.get("page"), ...replacement };
    if (q) query.set("q", q);
    if (state) query.set("state", state);
    if (page && page !== "1") query.set("page", page);
    return query.toString();
  }

  function settingsFiles(params) {
    const records = adminFiles.files || [];
    const previous = adminFiles.page > 1;
    const next = adminFiles.total > adminFiles.page * adminFiles.page_size;
    return `<section class="panel"><div class="heading-row"><h2 class="section-title">Arquivos e vínculos</h2></div>
      <form class="search-form" data-form="admin-files">
        <div class="field"><label for="files-q">Nome do arquivo ou pasta</label><input id="files-q" name="q" type="search" maxlength="150" value="${escape(params.get("q") || "")}"></div>
        <div class="field"><label for="files-state">Vínculo</label><select id="files-state" name="state">
          ${[["", "Todos"], ["unlinked", "Sem vínculo"], ["linked", "Vinculados"]].map(([value, caption]) =>
            `<option value="${value}"${(params.get("state") || "") === value ? " selected" : ""}>${caption}</option>`).join("")}</select></div>
        <button type="submit" class="button">${icons.search}Filtrar</button>
      </form>
      ${records.length ? `<div class="admin-rows">${records.map(file => `<article class="admin-row">
        <div><strong>${escape(file.filename)}</strong><small>${escape([file.folder, file.format?.toUpperCase(), humanSize(file.size)].filter(Boolean).join(" · "))}</small>
          ${file.available === false ? '<span class="tag">Arquivo indisponível</span>' : ""}
          ${file.issue_id ? `<small>Vínculo com ${escape(file.issue_title || "")}${file.issue_series ? ` · ${escape(file.issue_series)}` : ""}${file.issue_number ? ` · #${escape(file.issue_number)}` : ""}</small>` : ""}</div>
        <div class="actions">
          ${button(file.issue_id ? "Trocar vínculo" : "Vincular edição", "link-file", "", "", `data-id="${file.id}"`)}
          ${file.issue_id ? `${button("Saga e revisão", "edit-edition", "", "", `data-id="${file.id}"`)}${button("Remover vínculo", "unlink-file", "", "danger", `data-id="${file.id}"`)}` : ""}
        </div>
      </article>`).join("")}</div>` : empty("Nenhum arquivo encontrado.", catalog.drive_configured ? "Verifique os filtros ou sincronize a pasta do Drive." : "")}
      ${previous || next ? `<div class="actions" aria-label="Paginação">${previous ? `<a class="button" href="#/configuracoes?${escape(fileParams(params, { page: String(adminFiles.page - 1) }))}">${icons.back}Anterior</a>` : ""}<span>Página ${adminFiles.page}</span>${next ? `<a class="button" href="#/configuracoes?${escape(fileParams(params, { page: String(adminFiles.page + 1) }))}">Próxima${icons.forward}</a>` : ""}</div>` : ""}
    </section>`;
  }

  function settingsUsers() {
    return `<section class="panel"><div class="heading-row"><h2 class="section-title">Contas</h2>
      ${button("Criar leitor", "new-user", icons.plus)}</div>
      ${adminUsers.length ? `<div class="admin-rows">${adminUsers.map(account => `<article class="admin-row">
        <div><strong>${escape(account.username)}</strong><small>${account.role === "admin" ? "Administrador" : account.enabled ? (account.catalog_access ? "Leitor com acesso ao catálogo" : "Leitor aguardando acesso") : "Conta desativada"}</small></div>
        ${account.role === "reader" ? `<div class="actions">${button("Editar acesso", "edit-user", "", "", `data-id="${account.id}"`)}</div>` : ""}
      </article>`).join("")}</div>` : empty("Nenhuma conta encontrada.", "")}
    </section>`;
  }

  async function connectionInfo() {
    const health = await api("/health");
    const url = new URL(health.origin);
    if (url.protocol !== "https:") return null;
    const { default: qrcode } = await import("/static/vendor/qrcode-generator/qrcode.mjs");
    const qr = qrcode(0, "M");
    qr.addData(url.origin);
    qr.make();
    return { address: url.origin, qr: qr.createDataURL(6, 24) };
  }

  function settingsConnection(connection) {
    return `<section class="panel" aria-labelledby="connection-title">
      <h2 id="connection-title" class="section-title">Conexão no celular</h2>
      ${connection ? `<div class="connection-layout">
        <img src="${connection.qr}" class="connection-qr" alt="QR code para abrir o Aurus Comic no celular" width="220" height="220">
        <div class="form">
          <p>Escaneie com a câmera do celular e entre com sua conta. O PC e o túnel do ngrok precisam estar ligados.</p>
          <div class="field"><label for="connection-url">Endereço HTTPS</label>
            <input id="connection-url" type="url" value="${escape(connection.address)}" readonly></div>
          <div class="actions">${button("Copiar endereço", "copy-connection", "", "primary")}</div>
        </div></div>` :
        "<p>A estante ainda está configurada para acesso local. Inicie o túnel do ngrok e configure o endereço HTTPS para gerar o QR code.</p>"}
    </section>`;
  }

  function settings(subsection, params, connection) {
    const links = [["", "Arquivos e catálogo"], ["contas", "Contas"], ["conexao", "Conexão"]];
    return section(heading("Configurações") + `<nav class="secondary-nav" aria-label="Configurações">
      ${links.map(([key, label]) => `<a href="#/configuracoes${key ? "/" + key : ""}"${subsection === key ? ' aria-current="page"' : ""}>${label}</a>`).join("")}
      </nav><div class="admin-stack">${subsection === "contas" ? settingsUsers() :
        subsection === "conexao" ? settingsConnection(connection) : syncPanel() + settingsFiles(params)}</div>`);
  }

  function refreshCatalog() {
    return api("/catalog").then(data => {
      catalog = data;
      issueById = new Map(data.issues.map(issue => [issue.id, issue]));
      const organization = window.aurusColecoes?.(data.issues);
      curated = organization?.temas || [];
      directories = organization?.diretorios;
      editorialSagas = organization?.editoriais || [];
    });
  }

  function queueProgress(id, value) {
    if (!value.total || dismissingProgress.has(id)) return;
    const issue = issueById.get(id);
    if (!issue) return;
    const old = issue.progress;
    if (old?.page === value.page && old?.total === value.total && old?.mode === value.mode) return;
    issue.progress = { ...value, completed: completed(value), dismissed: Boolean(old?.dismissed && old.page === value.page), updated_at: new Date().toISOString() };
    const entry = progressQueue.get(id) || {};
    progressQueue.set(id, entry);
    entry.value = { ...value, revision: issue.progress_revision ?? 0 };
    clearTimeout(entry.timeout);
    entry.timeout = setTimeout(() => { void flushProgress(id); }, 250);
  }

  async function flushProgress(id) {
    const entry = progressQueue.get(id);
    if (!entry?.value) return;
    if (entry.sending) return entry.sending;
    clearTimeout(entry.timeout);
    const value = entry.value;
    entry.sending = api(`/files/${id}/progress`, "PUT", value, true).catch(error => {
      notify(error.message);
    }).then(() => {
      entry.sending = null;
      if (progressQueue.get(id) !== entry) return;
      if (entry.value !== value) return flushProgress(id);
      progressQueue.delete(id);
    });
    return entry.sending;
  }

  async function dismissProgress(id, control) {
    const issue = issueById.get(id);
    if (!issue?.progress || dismissingProgress.has(id)) return;
    const routeBefore = location.hash;
    const shelfScroll = control.closest(".shelf-track")?.scrollLeft;
    dismissingProgress.add(id);
    control.disabled = true;
    try {
      await flushProgress(id);
      const { revision } = await api(`/files/${id}/progress`, "DELETE");
      issue.progress_revision = revision;
      issue.progress.dismissed = true;
      if (location.hash === routeBefore && issueById.get(id) === issue) {
        await render(false);
        const track = main.querySelector("[data-reading-shelf] .shelf-track");
        if (track && shelfScroll !== undefined) track.scrollLeft = shelfScroll;
        (track || main.querySelector(".reading-tile .book-dismiss") || main).focus({ preventScroll: true });
      }
      notify("Removida de Continuar lendo. Seu ponto de leitura foi salvo.");
    } finally {
      dismissingProgress.delete(id);
      control.disabled = false;
    }
  }

  function resetUser() {
    window.aurusCapas.clear();
    clearTimeout(syncTimer);
    for (const entry of progressQueue.values()) clearTimeout(entry.timeout);
    progressQueue.clear();
    dismissingProgress.clear();
    catalog = null;
    issueById = new Map();
    curated = [];
    directories = undefined;
    editorialSagas = [];
    adminFiles = null;
    adminUsers = null;
    session = { user: null };
    if (modal.open) modal.close();
  }

  function installCovers(root) {
    window.aurusCapas.observe(root);
  }

  function moveShelf(track, direction) {
    const first = track.firstElementChild;
    if (!first?.nextElementSibling) return;
    const step = first.nextElementSibling.offsetLeft - first.offsetLeft;
    if (step <= 0) return;
    const visible = Math.max(1, Math.floor(track.clientWidth / step));
    const target = (Math.round(track.scrollLeft / step) + visible * direction) * step;
    track.scrollTo({ left: target, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth" });
  }

  function installBooksAndShelves() {
    installCovers(main);
    main.querySelectorAll("[data-carousel]").forEach(shelfElement => {
      const track = shelfElement.querySelector(".shelf-track");
      const back = shelfElement.querySelector('[data-action="shelf-back"]');
      const next = shelfElement.querySelector('[data-action="shelf-next"]');
      const update = () => {
        back.disabled = track.scrollLeft < 3;
        next.disabled = track.scrollLeft + track.clientWidth + 3 >= track.scrollWidth;
        shelfElement.classList.toggle("at-start", back.disabled);
        shelfElement.classList.toggle("at-end", next.disabled);
      };
      update();
      track.addEventListener("scroll", update, { passive: true });
      track.addEventListener("keydown", event => {
        if (event.target === track && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
          event.preventDefault();
          moveShelf(track, event.key === "ArrowRight" ? 1 : -1);
        }
      });
      const resize = new ResizeObserver(update);
      resize.observe(track);
      shelfObservers.add(resize);
    });
  }

  function watchSync(generation) {
    syncTimer = setTimeout(async () => {
      try {
        const state = await api("/admin/sync-status");
        if (generation !== renderId) return;
        catalog.sync = state;
        const status = main.querySelector("[data-sync-status]");
        if (status && catalog.sync?.state === "running") status.textContent = syncStatus();
        if (catalog.sync?.state === "running" || modal.open || document.activeElement?.closest("form")) {
          watchSync(generation);
        } else {
          await refreshCatalog();
          if (generation === renderId) await render(false);
        }
      } catch (error) {
        if (generation === renderId) notify(error.message);
      }
    }, 1800);
  }

  async function render(resetScroll = true) {
    const selected = route();
    if (!selected) return;
    const generation = ++renderId;
    window.aurusCapas.disconnect();
    tilePages.length = 0;
    shelfId = 0;
    clearTimeout(syncTimer);
    for (const observer of shelfObservers) observer.disconnect();
    shelfObservers.clear();
    if (reader) {
      reader();
      reader = null;
      for (const id of progressQueue.keys()) void flushProgress(id);
    }
    if (modal.open) modal.close();
    document.body.classList.remove("reader-route");
    if (resetScroll) window.scrollTo(0, 0);
    if (!session?.user) {
      login();
      return;
    }
    const [page = "", value, subvalue] = selected.parts;
    const params = selected.params;
    header(page === "edicao" || page === "arquivo" ? "edicoes" : page);
    try {
      if (!catalog) {
        loading();
        await refreshCatalog();
      }
      if (generation !== renderId) return;
      const legacy = page === "edicao" || page === "ler";
      const matches = legacy ? catalog.issues.filter(candidate => String(candidate.editorial_id) === value)
        .sort((a, b) => Number(b.readable) - Number(a.readable) || a.id - b.id) : [];
      const issue = legacy ? matches[0] : catalog.issues.find(candidate => String(candidate.id) === value);
      const sequence = editorialSagas.find(group => group.ordemDeLeitura &&
        group.id === params.get("colecao") && group.issues.some(item => item.id === issue?.id));
      switch (page) {
        case "":
          main.innerHTML = home();
          break;
        case "series":
        case "sagas":
          main.innerHTML = groupPage(page, value, params);
          break;
        case "colecoes":
          main.innerHTML = curatedPage(value, subvalue, params);
          break;
        case "edicoes":
          main.innerHTML = editionList(params);
          break;
        case "edicao":
        case "arquivo":
          main.innerHTML = edition(issue, sequence);
          break;
        case "minha-estante":
          main.innerHTML = personalShelf(value, subvalue);
          break;
        case "buscar":
          main.innerHTML = search(params);
          if (!params.has("q")) main.querySelector("#query").focus({ preventScroll: true });
          break;
        case "ler":
        case "ler-arquivo":
          if (!issue?.readable) {
            main.innerHTML = edition(issue, sequence);
            break;
          }
          chrome.replaceChildren();
          document.body.classList.add("reader-route");
          const readingIssue = params.get("reler") === "1" && completed(issue.progress) ?
            { ...issue, progress: { ...issue.progress, page: 1 } } : issue;
          reader = window.estanteReader.mount({
            element: main, issue: readingIssue, userId: session.user.id, icons, escape,
            onChange: progress => queueProgress(issue.id, progress),
            onNotice: notify, returnHref: `#/arquivo/${issue.id}${sequence ? `?colecao=${encodeURIComponent(sequence.id)}` : ""}`,
            sourceHref: safeUrl(issue.source_url, true), chapters: chapterNeighbors(issue, sequence), sequence: sequence?.id
          });
          break;
        case "configuracoes": {
          if (session.user.role !== "admin") {
            main.innerHTML = section(empty("Acesso restrito à administração.", ""));
            break;
          }
          loading();
          let connection;
          if (value === "contas") adminUsers = await api("/admin/users");
          else if (value === "conexao") connection = await connectionInfo();
          else adminFiles = await api(`/admin/files?${fileParams(params)}`);
          if (generation !== renderId) return;
          main.innerHTML = settings(value || "", params, connection);
          if (catalog.sync?.state === "running" && !value) watchSync(generation);
          break;
        }
        default:
          main.innerHTML = section(empty("Página não encontrada.", "", '<a class="button" href="#/">Ir para o início</a>'));
      }
      installBooksAndShelves();
      const metadataPanel = main.querySelector("[data-edition-metadata]");
      if (metadataPanel && issue?.release_gcd_id) {
        void loadEditionMetadata(issue, metadataPanel).catch(() => {
          if (metadataPanel.isConnected) metadataPanel.innerHTML = editionMetadata(issue);
        });
      }
    } catch (error) {
      if (generation !== renderId) return;
      if (error.status === 401) {
        resetUser();
        await window.readingCache.clear();
        login();
      } else {
        main.innerHTML = section(empty("Não foi possível carregar esta página", error.message, button("Tentar novamente", "reload")));
      }
    }
  }

  function createList() {
    openDialog("Nova lista", `<form class="form" data-form="new-list">
      <div class="field"><label for="list-name">Nome da lista</label><input id="list-name" name="name" maxlength="80" required autofocus></div>
      <div class="actions"><button type="submit" class="button primary">Criar lista</button></div><p class="form-error" role="alert"></p>
    </form>`);
  }

  function manageLists(id) {
    const issue = catalog.issues.find(candidate => candidate.id === id);
    if (!issue) return;
    if (!catalog.lists.length) {
      openDialog("Adicionar à lista", `<p>Crie uma lista para guardar esta edição.</p><div class="actions">${button("Nova lista", "new-list", icons.plus)}</div>`);
      return;
    }
    openDialog("Listas da edição", `<form class="form" data-form="issue-lists" data-id="${id}">
      ${catalog.lists.map(list => `<label class="check"><input type="checkbox" name="selected" value="${list.id}" ${list.file_ids.includes(id) ? "checked" : ""}>${escape(list.name)}</label>`).join("")}
      <div class="actions"><button type="submit" class="button primary">Salvar</button></div><p class="form-error" role="alert"></p>
    </form>`);
  }

  function editAccount(id) {
    const account = adminUsers.find(candidate => candidate.id === id);
    if (!account) return;
    openDialog(`Acesso de ${account.username}`, `<form class="form" data-form="edit-user" data-id="${id}">
      <label class="check"><input type="checkbox" name="enabled"${account.enabled ? " checked" : ""}>Conta ativa</label>
      <label class="check"><input type="checkbox" name="catalog_access"${account.catalog_access ? " checked" : ""}>Aprovar acesso ao catálogo completo</label>
      <div class="actions"><button type="submit" class="button primary">Salvar</button></div><p class="form-error" role="alert"></p></form>`);
  }

  function createAccount() {
    openDialog("Criar conta de leitor", `<form class="form" data-form="new-user">
      <div class="field"><label for="account-name">Usuário</label><input id="account-name" name="username" maxlength="64" required autocomplete="off"></div>
      <div class="field"><label for="account-password">Senha</label><input id="account-password" type="password" name="password" maxlength="256" required autocomplete="new-password"></div>
      <label class="check"><input type="checkbox" name="catalog_access">Aprovar acesso ao catálogo completo</label>
      <div class="actions"><button type="submit" class="button primary">Criar leitor</button></div><p class="form-error" role="alert"></p></form>`);
  }

  function fileRecord(id) {
    return adminFiles?.files?.find(candidate => candidate.id === id);
  }

  function linkFile(id) {
    const file = fileRecord(id);
    if (!file) return;
    openDialog("Vincular edição", `<form class="form" data-form="provider-search" data-id="${id}">
      <p>${escape(file.filename)}</p>
      <div class="field"><label for="meta-provider">Provedor</label><select id="meta-provider" name="provider">
        ${adminFiles.gcd_local_configured ? '<option value="gcd-local">Grand Comics Database · base local</option>' : ""}
        <option value="gcd">Grand Comics Database · API</option><option value="metron"${adminFiles.metron_configured === false ? " disabled" : ""}>Metron</option>
        <option value="open-library">Open Library · ISBN de encadernados</option>
      </select></div>
      <div class="form-grid"><div class="field"><label for="meta-series">Série</label><input id="meta-series" name="series" value="${escape(file.issue_series || "")}" required maxlength="150"></div>
        <div class="field" data-issue-number><label for="meta-number">Número</label><input id="meta-number" name="number" value="${escape(file.issue_number || "")}" maxlength="50"></div></div>
      <div class="form-grid" data-gcd-filters><div class="field"><label for="meta-country">País da série</label><select id="meta-country" name="country"><option value="br">Brasil</option><option value="">Todos</option></select></div>
        <div class="field"><label for="meta-year">Ano da série (opcional)</label><input id="meta-year" name="year" type="number" min="1000" max="2200"></div></div>
      <div class="actions"><button type="submit" class="button primary">${icons.search}Buscar edições</button></div><p class="form-error" role="alert"></p>
    </form><div id="provider-results" aria-live="polite"></div>
    <details class="metadata-import"><summary>Importar metadados por XML</summary>
      <form class="form" data-form="metadata-import" data-id="${id}">
        <div class="field"><label for="metadata-xml">ComicInfo.xml ou MetronInfo.xml</label><input id="metadata-xml" name="xml" type="file" accept=".xml,application/xml,text/xml" required></div>
        <div class="field"><label for="metadata-saga">Saga (opcional)</label><input id="metadata-saga" name="saga" value="${escape(file.saga || "")}" maxlength="120"></div>
        <div class="actions"><button type="submit" class="button primary">Importar e vincular</button></div><p class="form-error" role="alert"></p>
      </form>
    </details>`);
    const provider = modal.querySelector("#meta-provider");
    function updateProviderFields() {
      const livros = provider.value === "open-library";
      const local = provider.value === "gcd-local";
      modal.querySelector("[data-gcd-filters]").hidden = !local && provider.value !== "gcd";
      modal.querySelector("[data-issue-number]").hidden = livros;
      modal.querySelector("#meta-number").disabled = livros;
      modal.querySelector('label[for="meta-series"]').textContent = livros ? "ISBN" : "Série";
      modal.querySelector('label[for="meta-country"]').textContent = local ? "Idioma da série" : "País da série";
      modal.querySelector('#meta-country option[value="br"]').textContent = local ? "Português" : "Brasil";
      modal.querySelector("#provider-results").replaceChildren();
    }
    provider.addEventListener("change", updateProviderFields);
    updateProviderFields();
  }

  function editIssue(id) {
    const file = fileRecord(id);
    if (!file?.issue_id) return;
    const issue = catalog.issues.find(candidate => candidate.editorial_id === file.issue_id);
    openDialog("Saga e revisão", `<form class="form" data-form="edit-edition" data-id="${file.issue_id}">
      <p>${escape(file.issue_title || "")}</p>
      <div class="field"><label for="saga-name">Saga</label><input id="saga-name" name="saga" value="${escape(file.saga ?? issue?.saga ?? "")}" maxlength="120"></div>
      <label class="check"><input type="checkbox" name="needs_review"${(file.needs_review ?? issue?.needs_review) ? " checked" : ""}>Marcar para revisão</label>
      <div class="actions"><button type="submit" class="button primary">Salvar</button></div><p class="form-error" role="alert"></p>
    </form>`);
  }

  function confirm(action, id, title, description, caption) {
    openDialog(title, `<form class="form" data-form="${action}" data-id="${id}">
      <p>${escape(description)}</p><div class="actions"><button type="submit" class="button danger">${escape(caption)}</button>${button("Cancelar", "close")}</div><p class="form-error" role="alert"></p></form>`);
  }

  async function signOut() {
    if (signingOut) return;
    signingOut = true;
    if (reader) {
      reader();
      reader = null;
    }
    try {
      await Promise.all([...progressQueue.keys()].map(flushProgress));
      await api("/logout", "POST");
      accountChannel?.postMessage("logout");
      resetUser();
      await window.readingCache.clear();
      navigate("#/");
    } catch (error) {
      notify(error.message);
      void render(false);
    } finally {
      signingOut = false;
    }
  }

  document.addEventListener("click", async event => {
    const control = event.target.closest("[data-action]");
    const accountMenu = document.querySelector("#account-menu");
    if (accountMenu && !event.target.closest(".account")) {
      accountMenu.hidden = true;
      chrome.querySelector('[data-action="account"]').setAttribute("aria-expanded", "false");
    }
    if (!control || control.disabled) return;
    const { action } = control.dataset;
    const id = Number(control.dataset.id);
    try {
      switch (action) {
        case "close":
          modal.close();
          break;
        case "account":
          accountMenu.hidden = !accountMenu.hidden;
          control.setAttribute("aria-expanded", String(!accountMenu.hidden));
          if (!accountMenu.hidden) accountMenu.querySelector("a, button")?.focus();
          break;
        case "logout":
          void signOut();
          break;
        case "reload":
          void render(false);
          break;
        case "edition-lookup": {
          const issue = issueById.get(id);
          const panel = control.closest("[data-edition-metadata]");
          if (!issue || !panel) break;
          control.disabled = true;
          try { await loadEditionMetadata(issue, panel, true); }
          finally { control.disabled = false; }
          break;
        }
        case "shelf-back":
        case "shelf-next": {
          const track = control.closest("[data-carousel]").querySelector(".shelf-track");
          moveShelf(track, action === "shelf-next" ? 1 : -1);
          break;
        }
        case "tiles-next": {
          const page = tilePages[id];
          if (!page) break;
          const grid = control.closest("[data-tile-page]").querySelector("[data-paged-grid]");
          const firstNew = grid.children.length;
          const items = page.items.slice(page.offset, page.offset + tilesPerPage);
          grid.insertAdjacentHTML("beforeend", page.cards(items));
          page.offset += items.length;
          const first = grid.children[firstNew];
          for (const item of [...grid.children].slice(firstNew)) installCovers(item);
          (first?.matches("a") ? first : first?.querySelector("a"))?.focus({ preventScroll: true });
          if (page.offset >= page.items.length) control.remove();
          break;
        }
        case "dismiss-progress":
          await dismissProgress(id, control);
          break;
        case "favorite": {
          const issue = catalog.issues.find(candidate => candidate.id === id);
          const favorite = !issue.favorite;
          control.disabled = true;
          try {
            await api(`/files/${id}/favorite`, "PUT", { favorite });
            issue.favorite = favorite;
            control.disabled = false;
            control.setAttribute("aria-pressed", String(favorite));
            control.classList.toggle("pressed", favorite);
            control.innerHTML = favorite ? `${icons.check}Nos favoritos` : `${icons.heart}Favoritar`;
            const selected = route();
            if (selected && !selected.parts.length) {
              void render(false);
              main.querySelector(`[data-action="favorite"][data-id="${id}"]`)?.focus({ preventScroll: true });
            }
          } finally {
            control.disabled = false;
          }
          break;
        }
        case "new-list":
          createList();
          break;
        case "export-list": {
          control.disabled = true;
          try {
            const data = await api(`/lists/${id}/export`);
            const url = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2) + "\n"], { type: "application/json" }));
            const link = document.createElement("a");
            link.href = url;
            link.download = data.name.replace(/[<>:"/\\|?*\u0000-\u001f]/g, "-").replace(/[. ]+$/g, "") + ".json";
            document.body.append(link);
            link.click();
            link.remove();
            setTimeout(() => URL.revokeObjectURL(url), 1000);
            notify("Lista exportada.");
          } finally {
            control.disabled = false;
          }
          break;
        }
        case "import-list":
          openDialog("Importar lista", `<form class="form" data-form="import-list">
            <p>Escolha o JSON exportado pelo Aurus Comic. Ele será importado como uma nova lista.</p>
            <div class="field"><label for="list-json">Arquivo JSON</label><input id="list-json" name="file" type="file" accept=".json,application/json" required></div>
            <p class="form-error" role="alert"></p><div class="actions"><button type="submit" class="button primary">Importar lista</button></div>
          </form>`);
          break;
        case "copy-connection": {
          const field = document.querySelector("#connection-url");
          try {
            await navigator.clipboard.writeText(field.value);
            notify("Endereço copiado.");
          } catch {
            field.focus();
            field.select();
            notify("Endereço selecionado para copiar.");
          }
          break;
        }
        case "add-list":
          manageLists(id);
          break;
        case "delete-list":
          confirm("delete-list", id, "Excluir lista", "A lista e seus itens serão removidos da sua estante.", "Excluir lista");
          break;
        case "sync":
          control.disabled = true;
          await api("/admin/sync", "POST");
          await refreshCatalog();
          await render(false);
          break;
        case "link-file":
          linkFile(id);
          break;
        case "unlink-file":
          confirm("unlink-file", id, "Remover vínculo", "Os dados editoriais serão removidos deste arquivo. A leitura continuará disponível.", "Remover vínculo");
          break;
        case "edit-edition":
          editIssue(id);
          break;
        case "new-user":
          createAccount();
          break;
        case "edit-user":
          editAccount(id);
          break;
      }
    } catch (error) {
      control.disabled = false;
      notify(error.message);
    }
  });

  document.addEventListener("keydown", event => {
    const accountMenu = document.querySelector("#account-menu");
    if (event.key === "Escape" && accountMenu && !accountMenu.hidden) {
      const trigger = chrome.querySelector('[data-action="account"]');
      accountMenu.hidden = true;
      trigger.setAttribute("aria-expanded", "false");
      trigger.focus();
    }
  });

  document.addEventListener("submit", async event => {
    const form = event.target.closest("[data-form]");
    if (!form) return;
    event.preventDefault();
    const values = new FormData(form);
    const id = Number(form.dataset.id);
    const method = form.dataset.form;
    const submit = form.querySelector('button[type="submit"]');
    const errorBox = form.querySelector(".form-error");
    if (errorBox) errorBox.textContent = "";
    if (submit) submit.disabled = true;
    try {
      switch (method) {
        case "login":
          session = await api("/login", "POST", { username: values.get("username").trim(), password: values.get("password") });
          catalog = null;
          await render();
          break;
        case "catalog-search":
          navigate(`#/buscar?${new URLSearchParams({ q: values.get("q").trim() })}`);
          break;
        case "edition-filter":
          navigate(`#/edicoes?${new URLSearchParams(values)}`);
          break;
        case "group-filter":
          navigate(`#/${form.dataset.kind}?${new URLSearchParams({ q: values.get("q").trim() })}`);
          break;
        case "directory-filter":
          navigate(`${directoryHref(form.dataset.kind)}?${new URLSearchParams({ q: values.get("q").trim() })}`);
          break;
        case "drive-key": {
          try {
            await api("/admin/drive-key", "PUT", { api_key: values.get("api_key").trim() });
          } finally {
            form.querySelector('[name="api_key"]').value = "";
            values.delete("api_key");
          }
          await refreshCatalog();
          await render(false);
          notify("Chave validada. A sincronização começou.");
          break;
        }

        case "admin-files":
          navigate(`#/configuracoes?${new URLSearchParams(values)}`);
          break;
        case "new-list": {
          const list = await api("/lists", "POST", { name: values.get("name").trim() });
          catalog.lists.push(list);
          modal.close();
          navigate(`#/minha-estante/listas/${list.id}`);
          break;
        }
        case "import-list": {
          const file = values.get("file");
          if (!file?.size || file.size > 2_000_000) throw new Error("Selecione um JSON de lista com até 2 MB.");
          let data;
          try {
            data = JSON.parse(await file.text());
          } catch {
            throw new Error("O arquivo não contém um JSON válido.");
          }
          if (data?.format !== "aurus-comic-list" || data.version !== 1 ||
              typeof data.name !== "string" || !Array.isArray(data.items)) {
            throw new Error("Escolha um JSON de lista exportado pelo Aurus Comic.");
          }
          const result = await api("/lists/import", "POST", data);
          catalog.lists.push(result);
          modal.close();
          navigate(`#/minha-estante/listas/${result.id}`);
          notify(result.missing ? `Lista importada. ${result.missing} edição(ões) não foram encontradas no acervo.` : "Lista importada.");
          break;
        }
        case "delete-list":
          await api(`/lists/${id}`, "DELETE");
          catalog.lists = catalog.lists.filter(list => list.id !== id);
          modal.close();
          navigate("#/minha-estante/listas");
          notify("Lista excluída.");
          break;
        case "issue-lists": {
          const selected = new Set(values.getAll("selected").map(Number));
          for (const list of catalog.lists) {
            const present = selected.has(list.id);
            if (present === list.file_ids.includes(id)) continue;
            await api(`/lists/${list.id}/files/${id}`, "PUT", { present });
            if (present) list.file_ids.push(id);
            else list.file_ids = list.file_ids.filter(issueId => issueId !== id);
          }
          modal.close();
          notify("Listas atualizadas.");
          break;
        }
        case "provider-search": {
          const provider = values.get("provider");
          const resultsElement = modal.querySelector("#provider-results");
          const fields = { provider, series: values.get("series").trim(), number: (values.get("number") || "").trim() };
          if (provider === "gcd" || provider === "gcd-local") {
            fields.country = values.get("country");
            if (values.get("year")) fields.year = values.get("year");
          }
          resultsElement.textContent = "Buscando edições…";
          const { results } = await api(`/admin/metadata?${new URLSearchParams(fields)}`);
          if (!form.isConnected || !modal.open || form.querySelector("#meta-provider").value !== provider) break;
          const file = fileRecord(id);
          resultsElement.innerHTML = results.length ? `<form class="form provider-form" data-form="apply-link" data-id="${id}" data-provider="${provider}">
            <p>Escolha a edição correspondente.</p>
            ${results.map(record => `<label class="check"><input type="radio" name="external_id" value="${Number(record.id)}" required>
              <span><strong>${escape(record.title || record.series)}</strong><br>${escape([record.series, record.number ? `#${record.number}` : "", record.cover_date].filter(Boolean).join(" · "))}</span></label>`).join("")}
            <div class="field"><label for="link-saga">Saga (opcional)</label><input id="link-saga" name="saga" maxlength="120" value="${escape(file?.saga || "")}"></div>
            <div class="actions"><button type="submit" class="button primary">${file?.issue_id ? "Substituir vínculo" : "Vincular edição"}</button></div><p class="form-error" role="alert"></p>
          </form>` : empty("Nenhum resultado encontrado.", provider === "open-library" ? "Confira o ISBN da edição." : "Confira o título e os filtros ou selecione outra fonte.");
          break;
        }
        case "metadata-import": {
          const file = values.get("xml");
          if (!(file instanceof File) || !file.size || !file.name.toLowerCase().endsWith(".xml")) {
            throw new Error("Selecione um ComicInfo.xml ou MetronInfo.xml.");
          }
          if (file.size > 1024 * 1024) throw new Error("O arquivo XML excede 1 MB.");
          await api(`/admin/files/${id}/import`, "POST", { xml: await file.text(), saga: values.get("saga").trim() });
          await refreshCatalog();
          await render(false);
          notify("Metadados importados e edição vinculada.");
          break;
        }
        case "apply-link":
          await api(`/admin/files/${id}/link`, "POST", { provider: form.dataset.provider, external_id: Number(values.get("external_id")), saga: values.get("saga").trim() });
          await refreshCatalog();
          await render(false);
          notify("Edição vinculada.");
          break;
        case "unlink-file":
          await api(`/admin/files/${id}/link`, "DELETE");
          await refreshCatalog();
          await render(false);
          notify("Vínculo removido.");
          break;
        case "edit-edition":
          await api(`/admin/issues/${id}`, "PATCH", { saga: values.get("saga").trim(), needs_review: values.has("needs_review") });
          await refreshCatalog();
          await render(false);
          notify("Edição atualizada.");
          break;
        case "new-user":
          await api("/admin/users", "POST", { username: values.get("username").trim(), password: values.get("password"), catalog_access: values.has("catalog_access") });
          await render(false);
          notify("Conta de leitor criada.");
          break;
        case "edit-user":
          await api(`/admin/users/${id}`, "PATCH", { enabled: values.has("enabled"), catalog_access: values.has("catalog_access") });
          await render(false);
          notify("Acesso atualizado.");
          break;
      }
    } catch (error) {
      if (method === "provider-search" && form.isConnected) modal.querySelector("#provider-results").replaceChildren();
      if (errorBox) errorBox.textContent = error.message;
      else notify(error.message);
    } finally {
      if (submit) submit.disabled = false;
    }
  });

  document.querySelector(".skip-link").addEventListener("click", event => {
    event.preventDefault();
    main.focus();
    main.scrollIntoView({ block: "start" });
  });
  window.addEventListener("hashchange", () => { void render(); });
  window.addEventListener("pagehide", () => {
    for (const id of progressQueue.keys()) void flushProgress(id);
  });
  accountChannel?.addEventListener("message", event => {
    if (event.data !== "logout") return;
    if (reader) {
      reader();
      reader = null;
    }
    resetUser();
    void window.readingCache.clear();
    navigate("#/");
  });

  async function start() {
    if (!location.hash || route() === null) history.replaceState(null, "", "#/");
    try {
      session = await api("/session");
      await render();
    } catch (error) {
      main.innerHTML = section(empty("Não foi possível conectar ao Aurus Comic", error.message, '<button class="button" type="button" id="retry-start">Tentar novamente</button>'));
      main.querySelector("#retry-start").addEventListener("click", () => { void start(); }, { once: true });
    }
  }
  void start();
})();
