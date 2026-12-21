(() => {
  function numeros(primeiro, ultimo) {
    return Array.from({ length: ultimo - primeiro + 1 }, (_, indice) => primeiro + indice);
  }

  const vingadoresClassicos = ["vingadores", "vingadores 1963"];
  const novosVingadores = ["vingadores", "novos vingadores", "2013"];
  const vingadores2013 = ["vingadores", "2013"];
  const guerrasSecretas2015 = [
    { path: ["guerras secretas", "2015", "01 ultimos dias"], issues: [1] },
    { path: ["guerras secretas", "2015", "02 bem vindo ao mundo de batalha"], issues: [2, 3] },
    { path: ["guerras secretas", "2015", "04 zonas de guerra 2"], issues: [4] },
    { path: ["guerras secretas", "2015", "06 zonas de guerra 3"], issues: [5] },
    { path: ["guerras secretas", "2015", "07 tudo morre"], issues: [6, 7, 8, 9] },
  ];

  // As seleções usam os segmentos exatos do caminho após a raiz do Drive.
  // Cada faixa registra também as edições ausentes para evidenciar lacunas.
  window.aurusSagasEditoriais = [
    {
      id: "preparacao-guerras-secretas",
      title: "Preparação Guerras Secretas",
      kind: "roteiro",
      ordemDeLeitura: true,
      summary: "Incursões em Novos Vingadores #1–3, Tempo Esgotado intercalando Vingadores e Novos Vingadores, e Guerras Secretas (2015) #1–9.",
      selections: [
        { path: novosVingadores, issues: [1, 2, 3] },
        ...numeros(35, 44).flatMap(numero => [
          { path: vingadores2013, issues: [numero] },
          { path: novosVingadores, issues: [numero - 11] },
        ]),
        ...guerrasSecretas2015,
      ],
    },
    {
      id: "vingadores-vespa-cavaleiro-negro",
      title: "Vingadores: Vespa e Cavaleiro Negro",
      kind: "fase",
      summary: "Recorte da fase de Roger Stern em Vingadores (1963) #255–278, da entrada de Dane Whitman na formação liderada pela Vespa à transição após o ataque à Mansão.",
      source: "https://www.penguinrandomhouse.com/books/774370/marvel-masterworks-the-avengers-vol-25-by-roger-stern/9781302962319/",
      selections: [{ path: vingadoresClassicos, issues: numeros(255, 278) }],
    },
    {
      id: "vingadores-mansao-sob-cerco",
      title: "Vingadores: Mansão sob Cerco",
      kind: "saga",
      summary: "Barão Zemo reúne os Mestres do Terror e toma a Mansão dos Vingadores. O arco reúne Vingadores (1963) #270–277.",
      source: "https://www.penguinrandomhouse.com/books/854010/avengers-under-siege-marvel-renown-by-roger-stern/9781302972646/",
      selections: [{ path: vingadoresClassicos, issues: numeros(270, 277) }],
    },
    {
      id: "vingadores-conselho-dos-kangs",
      title: "Vingadores: O Conselho dos Kangs",
      kind: "saga",
      summary: "Vespa, Cavaleiro Negro e Hércules são arrastados ao Limbo enquanto Kang elimina suas variantes. O arco reúne Vingadores (1963) #267–269.",
      source: "https://prhcomics.com/wp-content/uploads/2023/03/PREVIEWS2021019_FINAL_JUNE_2023.pdf#page=117",
      selections: [{ path: vingadoresClassicos, issues: numeros(267, 269) }],
    },
    {
      id: "guerras-secretas-1984",
      title: "Guerras Secretas (1984)",
      kind: "saga",
      summary: "O Beyonder reúne heróis e vilões no Mundo Bélico. Minissérie principal, do #1 ao #12.",
      source: "https://www.penguinrandomhouse.com/books/694899/marvel-super-heroes-secret-wars-new-printing-by-jim-shooter/",
      selections: [{ path: ["guerras secretas", "1984"], issues: numeros(1, 12) }],
    },
    {
      id: "guerras-secretas-ii-1985",
      title: "Guerras Secretas II (1985)",
      kind: "saga",
      summary: "O Beyonder chega à Terra para entender a humanidade. Minissérie principal, do #1 ao #9.",
      source: "https://www.penguinrandomhouse.com/books/731463/secret-wars-ii-new-printing-by-jim-shooter/",
      selections: [{ path: ["guerras secretas", "ii"], issues: numeros(1, 9) }],
    },
    {
      id: "guerras-secretas-2015",
      title: "Guerras Secretas (2015)",
      kind: "saga",
      summary: "Da última incursão entre universos emerge um Mundo Bélico feito de realidades fragmentadas. Minissérie principal, do #1 ao #9.",
      source: "https://share.marvel.com/comics/discover/508/secret-wars",
      selections: guerrasSecretas2015,
    },
    {
      id: "guerra-civil-2006",
      title: "Guerra Civil (2006)",
      kind: "saga",
      summary: "A lei de registro dos super-humanos divide o Capitão América e o Homem de Ferro. Minissérie principal, do #1 ao #7.",
      source: "https://www.penguinrandomhouse.com/books/799375/civil-war-marvel-premier-collection-by-mark-millar/9781302965549/",
      selections: [{ path: ["guerra civil", "i"], issues: numeros(1, 7) }],
    },
    {
      id: "dinastia-m-2005",
      title: "Dinastia M (2005)",
      kind: "saga",
      summary: "Os heróis despertam em outra realidade, onde a família de Magneto governa. Minissérie principal, do #1 ao #8.",
      source: "https://www.penguinrandomhouse.com/books/709527/house-of-m-by-brian-michael-bendis/",
      selections: [{ path: ["dinastia m", "dinastia m 2005"], issues: numeros(1, 8) }],
    },
    {
      id: "aniquilacao-2006",
      title: "Aniquilação (2006)",
      kind: "saga",
      summary: "Nova reúne uma frente para conter Aniquilus e a Onda de Aniquilação. Minissérie principal, do #1 ao #6.",
      source: "https://prhcomics.com/book/?isbn=9781302963262",
      selections: [{ path: ["aniquilacao 2006"], issues: numeros(1, 6) }],
    },
    {
      id: "invasao-secreta-2008",
      title: "Invasão Secreta (2008)",
      kind: "saga",
      summary: "Os Skrulls se infiltram na Terra e põem em dúvida a identidade de quem a defende. Minissérie principal, do #1 ao #8.",
      source: "https://share.marvel.com/comics/discover/133/secret-invasion-the-complete-event",
      selections: [{ path: ["invasao secreta 2008"], issues: numeros(1, 8) }],
    },
    {
      id: "terra-das-sombras-2010",
      title: "Terra das Sombras (2010)",
      kind: "saga",
      summary: "O Demolidor assume a liderança do Tentáculo e ameaça o bairro que sempre protegeu. Minissérie principal, do #1 ao #5.",
      source: "https://www.penguinrandomhouse.com/books/747285/daredevil-shadowland-omnibus-cassaday-cover-new-printing-by-andy-diggle/",
      selections: [{ path: ["terra das sombras"], issues: numeros(1, 5) }],
    },
    {
      id: "reinado-diabolico-2021",
      title: "Reinado Diabólico (2021–2022)",
      kind: "saga",
      summary: "Como prefeito de Nova York, Wilson Fisk volta o poder da cidade contra seus heróis. Minissérie principal, do #1 ao #6.",
      source: "https://prhcomics.com/wp-content/uploads/2022/01/PREVIEWS2021005_APRIL_2022_FINAL.pdf#page=92",
      selections: [{ path: ["reinado diabolico"], issues: numeros(1, 6) }],
    },
  ];
})();
