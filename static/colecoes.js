(() => {
  "use strict";

  const ordem = new Intl.Collator("pt-BR", { numeric: true, sensitivity: "base" });

  function normalizar(value) {
    return String(value || "").normalize("NFD").replace(/\p{Diacritic}/gu, "")
      .toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
  }

  function ficha(issue) {
    const [raiz, ...nomes] = String(issue.folder || "").split(" / ")
      .map(pasta => pasta.trim().replace(/\s+/g, " ")).filter(Boolean);
    const pastas = nomes.map(normalizar);
    const nome = normalizar(String(issue.filename || "").replace(/(?:\.(?:pdf|cbz|cbr|cbt|zip|rar))+$/i, ""));
    return { issue, raiz: normalizar(raiz), nomes, pastas, nome, texto: normalizar([issue.title, issue.series, issue.saga, nome].join(" ")) };
  }

  function comparar(a, b) {
    return ordem.compare(a.pastas.join("/"), b.pastas.join("/")) ||
      ordem.compare(a.nome || a.issue.title, b.nome || b.issue.title) ||
      Number(a.issue.id) - Number(b.issue.id);
  }

  function semDuplicatas(fichas) {
    const unicas = new Map();
    for (const item of fichas) {
      const { issue, nome, pastas } = item;
      const chave = issue.editorial_id ? `editorial:${issue.editorial_id}` :
        nome ? `arquivo:${pastas.join("/")}/${nome.replace(/^copia de /, "")}` : `id:${issue.id}`;
      const anterior = unicas.get(chave);
      if (!anterior || (!anterior.issue.readable && issue.readable) ||
          (anterior.issue.readable === issue.readable && !anterior.issue.cover_url && issue.cover_url)) {
        unicas.set(chave, item);
      }
    }
    return [...new Map([...unicas.values()].map(({ issue }) => [issue.id, issue])).values()];
  }

  function lista(id, title, fichas) {
    return { id, title, fichas };
  }

  function colecao(id, title, summary, fichas, listas) {
    const issues = semDuplicatas(fichas.slice().sort(comparar));
    const lists = listas.filter(item => item.fichas.length).map(item => ({
      id: item.id, title: item.title, summary: item.summary, source: item.source,
      issues: semDuplicatas(item.ordemEditorial ? item.fichas : item.fichas.slice().sort(comparar))
    }));
    const featured = [];
    const vistos = new Set();
    const considerados = new Set(issues.map(issue => issue.id));
    function destaque(issue) {
      if (issue && considerados.has(issue.id) && !vistos.has(issue.id) && featured.length < 20) {
        featured.push(issue);
        vistos.add(issue.id);
      }
    }
    for (let pos = 0; pos < 20 && featured.length < 20; pos++) {
      for (const item of lists) destaque(item.issues[pos]);
    }
    for (const issue of issues) {
      if (featured.length === 20) break;
      destaque(issue);
    }
    return { id, title, summary, issues, lists, featured };
  }

  function quarteto(fichas) {
    const nomeEquipe = /\b(quarteto fantastico|fantastic four)\b/;
    const selecionadas = fichas.filter(item => nomeEquipe.test(item.texto) || item.pastas.some(pasta => nomeEquipe.test(pasta)));
    const daEquipe = selecionadas.filter(item => item.pastas[0] === "quarteto fantastico");
    return colecao("quarteto-fantastico", "Quarteto Fantástico", "Séries, minisséries e encontros da equipe.", selecionadas, [
      lista("serie-classica", "Série clássica", daEquipe.filter(item => item.pastas[1] === "quarteto fantastico vol 1")),
      lista("minisseries", "Minisséries e especiais", daEquipe.filter(item =>
        /^(1234|antitese|ciclos|grim+m noir|historia de vida|imaginautas|a guerra do acerto de contas)\b/.test(item.pastas[1] || ""))),
      lista("ultimate", "Quarteto Fantástico Ultimate", daEquipe.filter(item => item.pastas[1] === "ultimate quarteto fantastico")),
      lista("series-modernas", "Séries modernas", daEquipe.filter(item => /^20\d{2}$/.test(item.pastas[1] || ""))),
      lista("encontros", "Encontros com outros heróis", selecionadas.filter(item =>
        /\b(homem aranha e quarteto fantastico|x men quarteto fantastico|quarteto fantastico vs x men|superman quarteto fantastico)\b/
          .test(`${item.pastas.join(" ")} ${item.texto}`) && item.pastas[0] !== "grandes herois marvel"))
    ]);
  }

  function terrasEmColapso(fichas) {
    const evento = fichas.filter(item => item.pastas[0] === "guerras secretas" && item.pastas[1] === "2015");
    const listas = [
      lista("guerras-secretas-2015", "Guerras Secretas (2015) — Série principal", evento.filter(item =>
        item.pastas.length === 3 && /^(?:capitulo )?0\d$/.test(item.nome))),
      lista("tempo-esgotado", "Tempo Esgotado", evento.filter(item => item.pastas.includes("tempo esgotado"))),
      lista("cataclismo", "Cataclismo", evento.filter(item => item.pastas.includes("cataclismo"))),
      lista("ultimate-o-fim", "Ultimate: O Fim", evento.filter(item => item.pastas.includes("ultimate o fim") ||
        /^\d+ ultimate o fim\b/.test(item.nome)))
    ];
    return colecao("terras-em-colapso", "Terras em colapso", "Guerras Secretas (2015), seus prelúdios e o fim do Universo Ultimate.",
      listas.flatMap(item => item.fichas), listas);
  }

  function origens(fichas) {
    const listas = [
      lista("x-men", "X-Men: Origens", fichas.filter(item => item.pastas[0] === "x men" && item.pastas[1] === "origens")),
      lista("vingadores", "Vingadores: Origens", fichas.filter(item => item.pastas[0] === "vingadores" && item.pastas[1] === "origens 2010")),
      lista("wolverine", "Wolverine: Arma X", fichas.filter(item => /\barma x a origem de wolverine\b/.test(item.nome))),
      lista("fenix", "Fênix", fichas.filter(item => /\ba origem da fenix\b/.test(item.nome))),
      lista("galactus", "Galactus", fichas.filter(item => item.pastas[0] === "galactus" && item.pastas[1] === "a origem")),
      lista("quarteto", "Origens Fantásticas", fichas.filter(item => item.pastas[0] === "origens fantasticas 1996")),
      lista("ultimate", "Ultimate Origins", fichas.filter(item => item.pastas.includes("ultimate origins"))),
      lista("herois-marvel", "A Origem dos Heróis Marvel", fichas.filter(item => /\ba origem dos herois marvel\b/.test(item.nome)))
    ];
    for (const [id, pasta, title] of [
      ["feiticeira-escarlate-mercurio", "feiticeira escarlate", "Feiticeira Escarlate e Mercúrio"],
      ["homem-formiga-vespa", "homem formiga", "Homem-Formiga e Vespa"],
      ["luke-cage", "luke cage", "Luke Cage"],
      ["thor", "thor", "Thor"],
      ["visao", "visao", "Visão"]
    ]) {
      listas.push(lista(id, title, fichas.filter(item => item.pastas[0] === pasta && item.pastas[1] === "vingadores origens 2012")));
    }
    return colecao("origens", "Origens", "Histórias de origem por personagem e equipe.", listas.flatMap(item => item.fichas), listas);
  }

  function aranhaverso(fichas) {
    const selecionadas = fichas.filter(item => item.pastas[0] === "aranhaverso");
    const listas = [
      lista("2014", "Aranhaverso (2014)", selecionadas.filter(item => item.pastas[1] === "aranhaverso 2014")),
      lista("2019", "Aranhaverso (2019)", selecionadas.filter(item => item.pastas[1] === "aranhaverso 2019")),
      lista("no-limiar", "No Limiar do Aranhaverso", selecionadas.filter(item => /^no limiar do aranhaverso\b/.test(item.pastas[1] || "")))
    ];
    return colecao("aranhaverso", "Aranhaverso", "Séries e prelúdios do Aranhaverso.", selecionadas, listas);
  }

  const selecoes = [
    ["herois-de-rua", "Heróis de rua", "Vigilantes, detetives e heróis que defendem a cidade de perto.", [
      ["demolidor", "Demolidor", ["Demolidor / Volume 01", "Demolidor / Renascido", "Demolidor / A Queda de Murdock"]],
      ["jessica-jones", "Jessica Jones em Alias", ["Jessica Jones / ALIÁS - 2001"]],
      ["heroes-for-hire", "Luke Cage e Punho de Ferro", ["Luke Cage / 2017", "Luke Cage / 2018", "Punho de Ferro / Volume 01"]],
      ["justiceiro", "Justiceiro", ["Justiceiro"]]
    ]],
    ["alem-da-orbita", "Além da órbita", "Expedições e batalhas nos cantos mais distantes do universo Marvel.", [
      ["aniquilacao", "Aniquilação", ["Aniquilação (2006)", "Aniquilação Tormenta", "A Última Aniquilação"]],
      ["guardioes", "Guardiões da Galáxia", ["Guardiões da Galáxia / 2008", "Guardiões da Galáxia / 2013", "Asgardianos da Galáxia"]],
      ["surfista", "Surfista Prateado", ["Surfista Prateado"]],
      ["nova", "Nova", ["Nova"]]
    ]],
    ["magia-e-monstros", "Magia e monstros", "O lado sobrenatural da Marvel, dos feiticeiros aos caçadores de monstros.", [
      ["feiticaria", "Feitiçaria", ["Darkhold", "Arcana Mística (2007)", "Doutor Estranho / Danação", "Colégio Estranho (2020)"]],
      ["meia-noite", "Filhos da Meia-Noite e aliados", ["Filhos da Meia-Noite", "Espiritos da Vingança", "Legião dos Monstros (2007)"]],
      ["vampiros", "Blade e vampiros", ["Blade", "Drácula", "Motoqueiro Fantasma / Céus em Chama"]]
    ]],
    ["realidades-paralelas", "Realidades paralelas", "Versões da Marvel que seguem outros futuros, épocas e universos.", [
      ["marvel-1602", "Marvel 1602", ["Marvel 1602"]],
      ["futuros", "Futuros da Marvel", ["Homem-Aranha / 2099", "Wolverine / Velho Logan", "X - MEN / Dias de um Futuro Esquecido (1981)"]],
      ["e-se", "E se a história mudasse?", ["What If...? (2018)", "Dinastia M", "Heróis Renascem (2021)"]],
      ["fim", "Mundos em ruínas", ["Marvel Zombies", "Dark Ages (2021)"]]
    ]],
    ["nova-geracao", "A nova geração Marvel", "Jovens heróis que montam suas próprias equipes e assumem legados.", [
      ["jovens-vingadores", "Jovens Vingadores", ["Jovens Vingadores", "Vingadores / A Cruzada das Crianças"]],
      ["campeoes", "Campeões", ["Campeões"]],
      ["academia", "Da Academia à Arena", ["Vingadores / Academia Vingadores", "Vingadores / Arena Vingadores"]],
      ["legados", "Novos legados", ["Coração de Ferro", "Ms. Marvel / Nada Normal (2015)", "Miles Morales / Homem-Aranha (2019)"]]
    ]],
    ["wakanda", "Wakanda", "Histórias de T’Challa, Shuri e do povo de Wakanda.", [
      ["tchalla", "T’Challa e Wakanda", ["Pantera Negra / Uma Nação sob nossos pés (2016)", "Pantera Negra / A Tribo", "Pantera Negra / O Mundo de Wakanda"]],
      ["shuri", "Shuri", ["Shuri", "Wakanda (2022)", "Wakanda Para Sempre"]],
      ["imperio", "O Império Intergalático", ["Pantera Negra / O Império Intergalático de Wakanda"]]
    ]],
    ["simbiontes", "Simbiontes", "Venom, Carnificina e os eventos que espalham os simbiontes pela Marvel.", [
      ["venom", "Venom", ["Venom / Protetor Letal", "Venom / 2018", "Venom / Venomizados"]],
      ["carnificina", "Carnificina", ["Carnificina", "Culto ao Carnificina"]],
      ["rei-de-preto", "Rei de Preto", ["Rei de Preto (2020)", "Rei de Preto - Wiccano & Hulkling"]],
      ["venomverse", "Venomverse", ["Venomverse", "Venom / No Limiar do Venomverse"]]
    ]],
    ["krakoa", "A era de Krakoa", "Da fundação da nação mutante às crises que mudaram seus rumos.", [
      ["fundacao", "O começo da era", ["X - MEN / Dinastia X (2019)", "X - MEN / Poderes Dos X", "X - MEN / Trilha Do X (2021)"]],
      ["crossover", "X de Espadas", ["X - MEN / X De Espada"]],
      ["crises", "Crises em Krakoa", ["X - MEN / Inferno (2021)", "X - MEN / Pecados de Sinistro", "X - MEN / Imortais X-Men"]]
    ]]
  ];

  function estaNaPasta(item, partes) {
    return partes.every((pasta, i) => item.pastas[i] === pasta);
  }

  function tematicas(fichas) {
    return selecoes.map(([id, title, summary, partes]) => {
      const listas = partes.map(([slug, nome, pastas]) => {
        const caminhos = pastas.map(pasta => pasta.split(" / ").map(normalizar));
        return lista(slug, nome, fichas.filter(item => caminhos.some(partes => estaNaPasta(item, partes))));
      });
      return colecao(id, title, summary, listas.flatMap(item => item.fichas), listas);
    });
  }

  const decada70 = "1305/80th-anniversary-the-70s";
  const quartetoGuia = "1233/start-here-fantastic-four";
  const estreiaAranha = "homem aranha/amazing spider man";
  const estreiasHerois = [
    ["homem-aranha", "Homem-Aranha", "A estreia de Peter Parker em Amazing Fantasy #15 (1962) e o início de sua série solo.", "1130/start-here-spider-man", [[estreiaAranha, 0, 1, 2]]],
    ["quarteto-fantastico", "Quarteto Fantástico", "A formação da equipe em Fantastic Four #1 (1961) e as primeiras edições da série.", quartetoGuia, [["quarteto fantastico/quarteto fantastico vol 1", 1, 2, 3]]],
    ["x-men", "X-Men", "A estreia da equipe original em X-Men #1 (1963).", "2361/celebrate-60-years-of-the-x-men", [["x men/fabulosos x men/1963", 1, 2, 3]]],
    ["doutor-estranho", "Doutor Estranho", "A estreia de Stephen Strange em Strange Tales #110 (1963).", "2235/death-of-doctor-strange", [["strange tales", 110]]],
    ["demolidor", "Demolidor", "Daredevil #1 (1964) apresenta Matt Murdock e conta sua origem.", "877/daredevil-legacy", [["demolidor/volume 01", 1, 2, 3]]],
    ["pantera-negra", "Pantera Negra", "T’Challa estreia em Fantastic Four #52 (1966).", "27/fantastic-four-must-reads", [["quarteto fantastico/quarteto fantastico vol 1", 52, 53]]],
    ["motoqueiro-fantasma", "Motoqueiro Fantasma", "Johnny Blaze assume o papel em Marvel Spotlight #5 (1972).", decada70, [["marvel spotlight vol 1", 5, 6, 7]]],
    ["justiceiro", "Justiceiro", "Frank Castle estreia em The Amazing Spider-Man #129 (1974).", decada70, [[estreiaAranha, 129]]],
    ["punho-de-ferro", "Punho de Ferro", "Daniel Rand estreia em Marvel Premiere #15 (1974).", decada70, [["marvel premiere", "marvel premiere 15 punho de ferro 1974", "marvel premiere 16 punho de ferro 1974", "marvel premiere 17 punho de ferro 1974"]]],
    ["eternos", "Eternos", "A estreia da equipe de Jack Kirby em The Eternals #1 (1976).", "2224/eternals-by-neil-gaiman", [["eternos/1977", 1, 2, 3]]],
    ["scott-lang", "Homem-Formiga · Scott Lang", "A estreia de Scott Lang como Homem-Formiga em Marvel Premiere #47 (1979), seguida da conclusão da história.", "2359/scott-and-cassie-lang", [["marvel premiere", "marvel premiere 47 homem formiga 1979", "marvel premiere 48 homem formiga 1979"]]],
    ["mulher-hulk", "Mulher-Hulk", "Jennifer Walters estreia em The Savage She-Hulk #1 (1980).", "628/she-hulk-hits", [["she hulk/a selvagem mulher hulk vol 01", 1, 2, 3]]],
    ["jessica-jones", "Jessica Jones", "A estreia de Jessica Jones em Alias #1 (2001).", "796/defenders", [["jessica jones/alias 2001", 1, 2, 3]]],
    ["kamala-khan", "Ms. Marvel · Kamala Khan", "Uma aparição breve em Captain Marvel #14 (2013) e o começo da sua série Ms. Marvel em 2014.", "1426/ms-marvel-kamala-khan", [["capita marvel/2012", 14], ["ms marvel/nada normal 2015", 1, 2]]],
    ["spider-gwen", "Spider-Gwen", "Gwen Stacy como Mulher-Aranha em Edge of Spider-Verse #2 (2014), publicado no arquivo brasileiro como capítulo 03.", "1029/ghost-spider", [["aranhaverso/no limiar do aranhaverso 2014", 3]]]
  ];
  const estreiasRivais = [
    ["doutor-destino", "Doutor Destino", "Victor von Doom aparece pela primeira vez em Fantastic Four #5 (1962).", "185/the-best-of-the-worst-marvel-villains", [["quarteto fantastico/quarteto fantastico vol 1", 5]]],
    ["gata-negra", "Gata Negra", "Felicia Hardy estreia em The Amazing Spider-Man #194 (1979).", "1174/marvels-spider-man-the-heist", [[estreiaAranha, 194]]],
    ["venom", "Venom · Eddie Brock", "As aparições nas edições #299 e #300 de The Amazing Spider-Man (1988).", "713/venom-eddie-brock", [[estreiaAranha, 299, 300]]],
    ["carnificina", "Carnificina", "A estreia completa de Carnificina em The Amazing Spider-Man #361 (1992).", "https://www.comics.org/issue/83435/", [[estreiaAranha, 361]]]
  ];

  function estreias(fichas, id, title, summary, selecao) {
    const porArquivo = new Map(fichas.map(item => [`${item.pastas.join("/")}:${item.nome}`, item]));
    const listas = selecao.map(([slug, nome, descricao, fonte, caminhos]) => {
      const arquivos = caminhos.flatMap(([pasta, ...edicoes]) => edicoes.map(edicao => {
        const nome = typeof edicao === "number" ? `capitulo ${String(edicao).padStart(2, "0")}` : edicao;
        return porArquivo.get(`${pasta}:${nome}`);
      }));
      // A primeira edição precisa estar disponível para que a ficha realmente mostre a estreia.
      const edicoes = arquivos[0] ? arquivos.filter(Boolean) : [];
      return { ...lista(slug, nome, edicoes), summary: descricao,
        source: fonte.startsWith("https://") ? fonte : `https://share.marvel.com/comics/discover/${fonte}`, ordemEditorial: true };
    });
    return colecao(id, title, summary, listas.flatMap(item => item.fichas), listas);
  }

  const nomesPastas = {
    "capita-marvel": "Capitã Marvel", "cavaleiro-da-lua": "Cavaleiro da Lua", "hawkeye": "Gavião Arqueiro",
    "homem-coisa": "Homem-Coisa", "homem-de-gelo": "Homem de Gelo", "lobisomen": "Lobisomem",
    "mulher-aranha": "Mulher-Aranha", "she-hulk": "Mulher-Hulk", "x-men": "X-Men",
    "vingadores~origens-2010": "Vingadores: Origens (2010)", "x-men~origens": "X-Men: Origens",
    "guerras-secretas~1984": "Guerras Secretas (1984)", "guerras-secretas~ii": "Guerras Secretas II (1985)",
    "guerras-secretas~2015": "Guerras Secretas (2015)"
  };
  const equipesConhecidas = new Set([
    "x-men", "vingadores", "quarteto-fantastico", "guardioes-da-galaxia", "defensores", "campeoes",
    "eternos", "fugitivos", "inumanos", "jovens-vingadores", "thunderbolts", "a-force",
    "agentes-da-atlas", "fundacao-futuro", "filhos-da-meia-noite", "esquadrao-supremo", "supremos-2015",
    "invasores-2019", "guarda-invernal", "tropa-gama-2021", "guerreiros-de-teia", "asgardianos-da-galaxia"
  ]);

  function arvore(fichas, raiz) {
    const grupos = new Map();
    const inicio = { id: "", title: "", path: [], issues: [], children: [] };
    for (const item of fichas) {
      if (item.raiz !== raiz) continue;
      let pai = inicio;
      pai.issues.push(item.issue);
      for (let i = 0; i < item.pastas.length; i++) {
        const slug = item.pastas[i].replace(/ /g, "-");
        if (!slug) continue;
        const id = pai.id ? `${pai.id}~${slug}` : slug;
        let grupo = grupos.get(id);
        if (!grupo) {
          const title = nomesPastas[id] || item.nomes[i];
          grupo = { id, title, label: nomesPastas[id] || (pai.id ? `${pai.title} · ${title}` : title),
            path: [...pai.path, title], parentId: pai.id, issues: [], children: [] };
          grupos.set(id, grupo);
          pai.children.push(grupo);
        }
        grupo.issues.push(item.issue);
        pai = grupo;
      }
    }
    const ordenar = (a, b) => ordem.compare(a.title, b.title);
    for (const grupo of grupos.values()) grupo.children.sort(ordenar);
    const guerras = grupos.get("guerras-secretas");
    const ordemGuerras = ["guerras-secretas~1984", "guerras-secretas~ii", "guerras-secretas~2015"];
    guerras?.children.sort((a, b) => {
      const anoA = ordemGuerras.indexOf(a.id);
      const anoB = ordemGuerras.indexOf(b.id);
      return (anoA < 0 ? ordemGuerras.length : anoA) - (anoB < 0 ? ordemGuerras.length : anoB) || ordenar(a, b);
    });
    inicio.children.sort(ordenar);
    return { inicio, grupos };
  }

  function diretorios(fichas) {
    const personagens = arvore(fichas, "marvel individual");
    const acervo = arvore(fichas, "marvel drive");
    const equipes = acervo.inicio.children.filter(grupo => equipesConhecidas.has(grupo.id));
    const destaques = ["guerras-secretas", "vingadores~origens-2010", "x-men~origens", "vingadores~a-cruzada-das-criancas",
      "quarteto-fantastico~historia-de-vida", "invasao-secreta-2008", "rei-de-preto-2020", "x-men~a-saga-da-fenix-negra"]
      .map(id => acervo.grupos.get(id)).filter(Boolean);
    return { personagens, acervo, equipes, destaques };
  }

  function sagasEditoriais(fichas) {
    const porPasta = new Map();
    for (const item of fichas) {
      const path = item.pastas.join("/");
      if (!porPasta.has(path)) porPasta.set(path, []);
      porPasta.get(path).push(item);
    }
    const numero = ({ issue, nome }) => {
      const editorial = String(issue.number || "").trim();
      const doArquivo = /^(?:capitulo )?(\d+)$/.exec(nome)?.[1];
      return /^\d+$/.test(editorial) ? Number(editorial) : Number(doArquivo);
    };
    return (window.aurusSagasEditoriais || []).map(({ id, title, summary, source, kind, selections, ordemDeLeitura }) => {
      const candidatas = selections.flatMap(({ path, issues = [], files = [] }) => {
        const pasta = porPasta.get(path.map(normalizar).join("/")) || [];
        const nomes = new Set(files.map(normalizar));
        if (nomes.size) return pasta.filter(item => nomes.has(item.nome)).sort((a, b) => numero(a) - numero(b) || comparar(a, b));
        const porNumero = new Map();
        for (const item of pasta) {
          const n = numero(item);
          if (!porNumero.has(n)) porNumero.set(n, []);
          porNumero.get(n).push(item);
        }
        return issues.flatMap(n => {
          const copias = porNumero.get(n) || [];
          const melhor = copias.find(item => item.issue.readable && item.issue.cover_url) || copias.find(item => item.issue.readable) || copias[0];
          return melhor ? [melhor] : [];
        });
      });
      const issues = semDuplicatas(candidatas);
      const expected = selections.reduce((total, item) => total + (item.issues?.length || item.files?.length || 0), 0);
      return { id, title, summary, source, kind, issues, expected, lists: [], ordemDeLeitura };
    }).filter(grupo => grupo.issues.length);
  }

  window.aurusColecoes = issues => {
    const fichas = issues.map(ficha);
    return {
      temas: [quarteto(fichas), terrasEmColapso(fichas), origens(fichas), aranhaverso(fichas),
        estreias(fichas, "surgimento-dos-herois", "Surgimento dos heróis", "As primeiras aparições e histórias iniciais disponíveis no acervo.", estreiasHerois),
        estreias(fichas, "estreias-dos-rivais", "Estreias dos rivais", "As primeiras histórias de antagonistas e rivais da Marvel.", estreiasRivais),
        ...tematicas(fichas)]
        .filter(grupo => grupo.issues.length),
      diretorios: diretorios(fichas), editoriais: sagasEditoriais(fichas)
    };
  };
})();
