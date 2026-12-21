use crate::{acervo::ItemDrive, banco::Banco, metadados::Metadados};

fn banco_temporario() -> (tempfile::TempDir, Banco) {
    let diretorio = tempfile::tempdir().unwrap();
    let banco = Banco::abrir(&diretorio.path().join("estante.sqlite3")).unwrap();
    (diretorio, banco)
}

fn arquivo(versao: &str) -> ItemDrive {
    ItemDrive {
        id: "id-de-arquivo-so-para-teste".into(),
        nome: "nome do arquivo deve permanecer no painel.cbz".into(),
        pasta: "Pasta de teste".into(),
        formato: "cbz".into(),
        tamanho: Some(2700),
        versao: versao.into(),
        chave_conteudo: None,
        url: "https://drive.google.com/file/d/id-de-arquivo-so-para-teste/view".into(),
    }
}

#[test]
fn capa_extraida_por_arquivo_aparece_e_acompanha_a_revisao() {
    let (diretorio, banco) = banco_temporario();
    banco.trocar_arquivos(vec![arquivo("1")]).unwrap();
    let catalogo = banco.catalogo(1).unwrap();
    let id = catalogo[0]["id"].as_i64().unwrap();
    let versao = catalogo[0]["version"].as_str().unwrap();
    let conexao = rusqlite::Connection::open(diretorio.path().join("estante.sqlite3")).unwrap();
    conexao
        .execute(
            "INSERT INTO file_covers VALUES (?1,?2,?3,1)",
            rusqlite::params![id, versao, &[0xff_u8, 0xd8, 0xff][..]],
        )
        .unwrap();
    let cartao = banco.catalogo(1).unwrap().pop().unwrap();
    assert_eq!(cartao["cover_from_file"], true);
    assert_eq!(cartao["cover_url"], format!("/api/files/{id}/cover"));
    assert_eq!(banco.capa_arquivo(id).unwrap().0, "image/jpeg");

    banco.trocar_arquivos(vec![arquivo("2")]).unwrap();
    assert!(banco.catalogo(1).unwrap()[0]["cover_url"].is_null());
    assert!(banco.capa_arquivo(id).is_err());
}

#[test]
fn capa_e_ficha_continuam_quando_so_os_metadados_do_drive_mudam() {
    let (diretorio, banco) = banco_temporario();
    let mut primeiro = arquivo("1");
    primeiro.chave_conteudo = Some("revision:primeira".into());
    banco.trocar_arquivos(vec![primeiro]).unwrap();
    let edicoes = banco.catalogo(1).unwrap();
    let id = edicoes[0]["id"].as_i64().unwrap();
    let versao = edicoes[0]["version"].as_str().unwrap();
    let conexao = rusqlite::Connection::open(diretorio.path().join("estante.sqlite3")).unwrap();
    conexao
        .execute(
            "INSERT INTO file_covers VALUES (?1,?2,?3,1)",
            rusqlite::params![id, versao, &[0xff_u8, 0xd8, 0xff][..]],
        )
        .unwrap();
    conexao
        .execute(
            "INSERT INTO file_release_matches VALUES (?1,?2,137)",
            rusqlite::params![id, versao],
        )
        .unwrap();

    let mut mesmos_bytes = arquivo("2");
    mesmos_bytes.chave_conteudo = Some("revision:primeira".into());
    banco.trocar_arquivos(vec![mesmos_bytes]).unwrap();
    let lote = banco.capas_arquivos(&[id, id + 1]).unwrap();
    assert_eq!(lote.len(), 1);
    assert_eq!(lote[0].imagem, [0xff, 0xd8, 0xff]);
    assert_eq!(banco.referencia_gcd(id).unwrap(), Some(137));

    let mut novos_bytes = arquivo("3");
    novos_bytes.chave_conteudo = Some("revision:segunda".into());
    banco.trocar_arquivos(vec![novos_bytes]).unwrap();
    assert!(banco.capas_arquivos(&[id]).unwrap().is_empty());
    assert_eq!(banco.referencia_gcd(id).unwrap(), None);
}

#[test]
fn nomes_do_acervo_separam_serie_saga_e_edicao() {
    use crate::nomes::rotulos;

    let xmen = rotulos(
        "Capítulo 005.pdf",
        "MARVEL DRIVE / X - MEN / Fabulosos X-Men  / 1963",
        None,
        None,
        None,
        None,
    );
    assert_eq!(xmen.titulo, "Fabulosos X-Men #5");
    assert_eq!(xmen.serie, "Fabulosos X-Men (1963)");
    assert_eq!(xmen.numero, "5");
    assert!(xmen.saga.is_empty());

    let guerra = rotulos(
        "CapÃ­tulo 02.cbz",
        "MARVEL DRIVE / Guerra Civil / II",
        None,
        None,
        None,
        None,
    );
    assert_eq!(guerra.titulo, "Guerra Civil II #2");
    assert_eq!(guerra.saga, "Guerra Civil II");

    let aranha = rotulos(
        "Capítulo 01",
        "MARVEL INDIVIDUAL / Homem-Aranha / 2099 / 1992",
        None,
        None,
        None,
        None,
    );
    assert_eq!(aranha.serie, "Homem-Aranha 2099 (1992)");
    assert_eq!(aranha.titulo, "Homem-Aranha 2099 #1");

    let pantera = rotulos(
        "black.panther.v4.021.cbz.zip",
        "MARVEL INDIVIDUAL / Pantera Negra  / Volume 04",
        None,
        None,
        None,
        None,
    );
    assert_eq!(pantera.titulo, "Pantera Negra #21");
    assert_eq!(pantera.serie, "Pantera Negra — Vol. 4");

    let guerras_secretas = rotulos(
        "085-Anos-de-um-Futuro-Esquecido.pdf",
        "MARVEL DRIVE / Guerras Secretas / 2015 / 04 - Zonas de Guerra 2 / Anos de Um Futuro Esquecido",
        None,
        None,
        None,
        None,
    );
    assert_eq!(
        guerras_secretas.titulo,
        "Anos de um Futuro Esquecido — Leitura 85"
    );
    assert_eq!(guerras_secretas.saga, "Guerras Secretas (2015)");
    assert!(guerras_secretas.numero.is_empty());

    let especial = rotulos(
        "001 Especial de Natal",
        "MARVEL DRIVE / X - MEN / Fabulosos X-Men / 2018 / ANUAL - Especial De Natal - Guerra Dos Reinos",
        None,
        None,
        None,
        None,
    );
    assert_eq!(especial.titulo, "Fabulosos X-Men — Especial de Natal");
}

#[test]
fn catalogo_tem_origem_independente_e_atualizar_drive_preserva_edicao() {
    let (_temporario, banco) = banco_temporario();
    banco.trocar_arquivos(vec![arquivo("1")]).unwrap();
    let sem_metadados = banco.catalogo(1).unwrap().pop().unwrap();
    assert!(sem_metadados["editorial_id"].is_null());
    assert!(sem_metadados["cover_url"].is_null());
    assert_eq!(
        sem_metadados["title"],
        "nome do arquivo deve permanecer no painel"
    );
    assert_eq!(sem_metadados["readable"], true);
    let (_, arquivos) = banco.arquivos("", 1, "unlinked").unwrap();
    let id_arquivo = arquivos[0]["id"].as_i64().unwrap();
    assert_eq!(sem_metadados["id"], id_arquivo);
    assert_eq!(banco.arquivo_leitura(id_arquivo).unwrap().formato, "cbz");
    let dados = Metadados::importar_xml(
        "<ComicInfo><Title>O título editorial</Title><Series>Série editorial</Series><Number>27</Number><Summary>Resumo editorial</Summary><Year>2001</Year><Month>8</Month></ComicInfo>"
    ).unwrap();
    let id = banco.vincular(id_arquivo, &dados, "Saga").unwrap();
    let edicao = banco.catalogo(1).unwrap().pop().unwrap();
    assert_eq!(edicao["title"], "O título editorial");
    assert_eq!(edicao["description"], "Resumo editorial");
    assert_eq!(edicao["series"], "Série editorial");
    assert_eq!(edicao["saga"], "Saga");
    assert_eq!(edicao["cover_date"], "2001-08");
    assert!(edicao["cover_url"].is_null());

    let mut renomeado = arquivo("2");
    renomeado.nome = "qualquer outro nome.cbz".into();
    banco.trocar_arquivos(vec![renomeado]).unwrap();
    let depois = banco.catalogo(1).unwrap().pop().unwrap();
    assert_eq!(depois["id"], id_arquivo);
    assert_eq!(depois["editorial_id"], id);
    assert_eq!(depois["title"], edicao["title"]);
    assert_ne!(depois["version"], edicao["version"]);

    banco.trocar_arquivos(Vec::new()).unwrap();
    assert!(banco.catalogo(1).unwrap().is_empty());
    assert!(banco.arquivo_leitura(id_arquivo).is_err());
}

#[test]
fn progresso_listas_e_sessoes_sao_isolados_por_conta() {
    let (_temporario, banco) = banco_temporario();
    let dona = banco
        .criar_usuario("admin-teste", "hash-de-teste", "admin", true)
        .unwrap();
    let leitor = banco
        .criar_usuario("leitor", "hash-de-teste", "reader", true)
        .unwrap();
    banco.trocar_arquivos(vec![arquivo("1")]).unwrap();
    let (_, arquivos) = banco.arquivos("", 1, "unlinked").unwrap();
    let dados =
        Metadados::importar_xml("<ComicInfo><Series>Série</Series><Number>1</Number></ComicInfo>")
            .unwrap();
    let edicao = arquivos[0]["id"].as_i64().unwrap();
    banco
        .progresso(dona.id, edicao, 3, 12, "spread", 0)
        .unwrap();
    banco.favorito(dona.id, edicao, true).unwrap();
    let lista = banco.criar_lista(dona.id, "Minha lista").unwrap()["id"]
        .as_i64()
        .unwrap();
    banco.lista_edicao(dona.id, lista, edicao, true).unwrap();
    assert!(banco.lista_edicao(leitor.id, lista, edicao, false).is_err());
    assert!(banco.excluir_lista(leitor.id, lista).is_err());
    assert!(banco.catalogo(leitor.id).unwrap()[0]["progress"].is_null());
    assert_eq!(banco.catalogo(leitor.id).unwrap()[0]["favorite"], false);
    assert!(banco.listas(leitor.id).unwrap().is_empty());
    banco.vincular(edicao, &dados, "").unwrap();
    banco.desvincular(edicao).unwrap();
    assert_eq!(banco.catalogo(dona.id).unwrap()[0]["progress"]["page"], 3);
    assert_eq!(banco.catalogo(dona.id).unwrap()[0]["favorite"], true);
    assert_eq!(banco.listas(dona.id).unwrap()[0]["file_ids"][0], edicao);
    banco.criar_sessao("sessao-leitor", leitor.id, 300).unwrap();
    assert!(banco.sessao("sessao-leitor").unwrap().is_some());
    banco.editar_leitor(leitor.id, false, false).unwrap();
    assert!(banco.sessao("sessao-leitor").unwrap().is_none());
}

#[test]
fn progresso_conclui_na_ultima_pagina_ou_dupla_inclusive_para_dados_antigos() {
    let (diretorio, banco) = banco_temporario();
    let leitora = banco
        .criar_usuario("admin-teste", "hash", "admin", true)
        .unwrap();
    banco.trocar_arquivos(vec![arquivo("1")]).unwrap();
    let edicao = banco.catalogo(leitora.id).unwrap()[0]["id"]
        .as_i64()
        .unwrap();
    rusqlite::Connection::open(diretorio.path().join("estante.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO file_progress VALUES (?1,?2,12,12,'single','2026-09-01T09:00:00.000Z')",
            rusqlite::params![leitora.id, edicao],
        )
        .unwrap();
    let ler = || banco.catalogo(leitora.id).unwrap().pop().unwrap();
    assert_eq!(ler()["progress"]["completed"], true);
    assert_eq!(ler()["progress"]["dismissed"], false);
    assert_eq!(ler()["progress_revision"], 0);
    for (pagina, total, modo, concluido) in [
        (11, 12, "single", false),
        (11, 12, "spread", true),
        (10, 11, "spread", false),
        (11, 11, "spread", true),
    ] {
        banco
            .progresso(leitora.id, edicao, pagina, total, modo, 0)
            .unwrap();
        assert_eq!(ler()["progress"]["completed"], concluido);
    }
}

#[test]
fn remover_da_fila_preserva_marcador_e_ignora_gravacoes_atrasadas() {
    let (_diretorio, banco) = banco_temporario();
    let primeira = banco
        .criar_usuario("admin-teste", "hash", "admin", true)
        .unwrap();
    let segunda = banco
        .criar_usuario("leitora", "hash", "reader", true)
        .unwrap();
    banco.trocar_arquivos(vec![arquivo("1")]).unwrap();
    let edicao = banco.catalogo(primeira.id).unwrap()[0]["id"]
        .as_i64()
        .unwrap();
    let ler = |usuario| banco.catalogo(usuario).unwrap().pop().unwrap();
    banco
        .progresso(primeira.id, edicao, 3, 12, "single", 0)
        .unwrap();
    banco
        .progresso(segunda.id, edicao, 5, 12, "single", 0)
        .unwrap();

    let revisao = banco.ocultar_progresso(primeira.id, edicao).unwrap();
    assert_eq!(
        banco.ocultar_progresso(primeira.id, edicao).unwrap(),
        revisao
    );
    banco
        .progresso(primeira.id, edicao, 7, 12, "single", 0)
        .unwrap();
    banco
        .progresso(primeira.id, edicao, 3, 12, "spread", revisao)
        .unwrap();
    assert_eq!(ler(primeira.id)["progress"]["dismissed"], true);
    assert_eq!(ler(primeira.id)["progress"]["page"], 3);
    assert_eq!(ler(primeira.id)["progress_revision"], revisao);
    assert_eq!(ler(segunda.id)["progress"]["dismissed"], false);
    assert_eq!(ler(segunda.id)["progress"]["page"], 5);

    banco
        .progresso(primeira.id, edicao, 4, 12, "single", revisao)
        .unwrap();
    assert_eq!(ler(primeira.id)["progress"]["dismissed"], false);
    assert_eq!(ler(primeira.id)["progress"]["page"], 4);
    let nova_revisao = banco.ocultar_progresso(primeira.id, edicao).unwrap();
    assert!(nova_revisao > revisao);
    banco
        .progresso(primeira.id, edicao, 8, 12, "single", revisao)
        .unwrap();
    assert_eq!(ler(primeira.id)["progress"]["dismissed"], true);
    assert_eq!(ler(primeira.id)["progress"]["page"], 4);
}

#[test]
fn senha_curta_e_aceita_e_guardada_com_hash() {
    let senha = "1234";
    assert!(crate::auth::senha_valida(senha).is_ok());
    assert!(crate::auth::senha_valida("").is_err());
    let hash = crate::auth::hash_senha(senha).unwrap();
    assert_ne!(hash, senha);
    assert!(crate::auth::verificar_senha(senha, &hash));
}
