use std::{collections::HashMap, sync::LazyLock};

use serde::Deserialize;

#[derive(Deserialize)]
struct Revisao {
    nomes: HashMap<String, String>,
    subseries: HashMap<String, String>,
    edicoes: HashMap<String, String>,
    sagas: HashMap<String, String>,
}

static REVISAO: LazyLock<Revisao> = LazyLock::new(|| {
    serde_json::from_str(include_str!("nomes-acervo.json")).expect("nomes revisados do acervo")
});

pub struct Rotulos {
    pub titulo: String,
    pub serie: String,
    pub saga: String,
    pub numero: String,
}

struct Pasta {
    obra: String,
    serie: String,
    saga: String,
}

pub fn rotulos(
    arquivo: &str,
    pasta: &str,
    titulo_editorial: Option<&str>,
    serie_editorial: Option<&str>,
    saga_editorial: Option<&str>,
    numero_editorial: Option<&str>,
) -> Rotulos {
    let pasta = organizar_pasta(pasta);
    let nome = nome_arquivo(arquivo);
    let (mut titulo, numero) = nome_edicao(&nome, &pasta);
    let numero = numero_editorial
        .filter(|n| !n.trim().is_empty())
        .map(str::trim)
        .unwrap_or(&numero)
        .to_owned();
    let mut serie = pasta.serie;
    if let Some(editorial) = serie_editorial.filter(|s| !s.trim().is_empty()) {
        let editorial = formatar_nome(editorial);
        if serie.is_empty() || (chave(&editorial) != chave(&pasta.obra) && pasta.saga.is_empty()) {
            serie = editorial;
        }
    }
    if let Some(editorial) = titulo_editorial.filter(|s| !s.trim().is_empty()) {
        let cru = serie_editorial.unwrap_or_default();
        let base = formatar_nome(cru);
        let generico = !numero.is_empty()
            && [format!("{cru} #{numero}"), format!("{cru} {numero}")]
                .iter()
                .any(|modelo| chave(modelo) == chave(editorial));
        titulo = if generico && !base.is_empty() {
            format!("{base} #{numero}")
        } else {
            formatar_nome(editorial)
        };
    }
    let saga = saga_editorial
        .filter(|s| !s.trim().is_empty())
        .map(formatar_nome)
        .unwrap_or(pasta.saga);
    Rotulos {
        titulo,
        serie,
        saga,
        numero,
    }
}

fn chave(nome: &str) -> String {
    nome.to_lowercase()
        .replace("x - men", "x-men")
        .replace("homem - aranha", "homem-aranha")
        .replace("x - force", "x-force")
}

fn tipografia(nome: &str) -> String {
    let mut nivelado = nome.replace(['\u{feff}', '\u{200b}'], "").replace('_', " ");
    for (origem, correta) in [
        ("â€™", "’"),
        ("â€“", "–"),
        ("â€”", "—"),
        ("Ã¡", "á"),
        ("Ã ", "à"),
        ("Ã¢", "â"),
        ("Ã£", "ã"),
        ("Ã©", "é"),
        ("Ãª", "ê"),
        ("Ã­", "í"),
        ("Ã³", "ó"),
        ("Ã´", "ô"),
        ("Ãµ", "õ"),
        ("Ãº", "ú"),
        ("Ã§", "ç"),
        ("Ã‰", "É"),
        ("Ã‡", "Ç"),
        ("Âº", "º"),
        ("Âª", "ª"),
        ("X - MEN", "X-Men"),
        ("X - Men", "X-Men"),
        ("X-men", "X-Men"),
        ("Homem - Aranha", "Homem-Aranha"),
        ("Homen-Aranha", "Homem-Aranha"),
        (" | ", " — "),
    ] {
        if nivelado.contains(origem) {
            nivelado = nivelado.replace(origem, correta);
        }
    }
    nivelado.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn formatar_nome(nome: &str) -> String {
    let nome = tipografia(nome);
    if let Some(revisado) = REVISAO.nomes.get(&chave(&nome)) {
        return revisado.clone();
    }
    let caixa_alta = nome.chars().any(char::is_uppercase) && !nome.chars().any(char::is_lowercase);
    nome.split_whitespace()
        .enumerate()
        .map(|(indice, parte)| {
            let minusculo = parte.to_lowercase();
            let conector = matches!(
                minusculo.as_str(),
                "de" | "da" | "das" | "do" | "dos" | "e" | "em" | "ao" | "aos" | "para" | "com"
            );
            if indice > 0 && conector {
                return minusculo;
            }
            if caixa_alta
                && parte.chars().count() > 2
                && !parte.contains('.')
                && !matches!(parte, "III" | "X-MEN" | "X-FORCE" | "DC" | "HQ")
            {
                let mut letras = minusculo.chars();
                return letras
                    .next()
                    .into_iter()
                    .flat_map(char::to_uppercase)
                    .chain(letras)
                    .collect();
            }
            parte.to_owned()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn extrair_ano(nome: &str) -> (&str, Option<&str>) {
    if let Some((base, sufixo)) = nome.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
        && eh_ano(sufixo)
    {
        return (base, Some(sufixo));
    }
    (nome, None)
}

fn eh_ano(texto: &str) -> bool {
    texto.len() == 4
        && texto
            .parse::<u16>()
            .is_ok_and(|ano| (1900..=2050).contains(&ano))
}

fn numero_de(texto: &str) -> Option<String> {
    let n = texto.trim_start_matches(['#', '№']);
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse::<u32>()
        .ok()
        .filter(|n| *n <= 9999)
        .map(|n| n.to_string())
}

fn sufixo_edicao(texto: &str) -> Option<String> {
    let (rotulo, n) = texto.split_once(' ')?;
    let n = numero_de(n)?;
    match rotulo {
        "volume" | "vol." | "vol" | "v" => Some(format!("Vol. {n}")),
        "parte" => Some(format!("Parte {n}")),
        _ => None,
    }
}

fn cortar_ordem(texto: &str) -> &str {
    match texto.split_once(['-', ' ']) {
        Some((prefixo, resto))
            if (2..=3).contains(&prefixo.len())
                && numero_de(prefixo).is_some()
                && resto
                    .trim_start_matches([' ', '-'])
                    .starts_with(char::is_alphabetic) =>
        {
            resto.trim_start_matches([' ', '-'])
        }
        _ => texto,
    }
}

fn organizar_pasta(pasta: &str) -> Pasta {
    let partes = pasta
        .split(" / ")
        .map(tipografia)
        .filter(|nome| {
            !nome.is_empty()
                && !matches!(chave(nome).as_str(), "marvel drive" | "marvel individual")
        })
        .collect::<Vec<_>>();
    let familia = partes
        .first()
        .map(|nome| formatar_nome(extrair_ano(nome).0))
        .unwrap_or_default();
    let mut obra = String::new();
    let mut ano = None;
    let mut complemento = None;
    let mut saga = String::new();
    for (pos, cru) in partes.iter().enumerate() {
        let nome = cortar_ordem(cru);
        let (base, ano_embutido) = extrair_ano(nome);
        let bonito = formatar_nome(base);
        let chave_base = chave(&bonito);
        let proxima = partes.get(pos + 1).map(String::as_str);
        if saga.is_empty() {
            saga = match (chave_base.as_str(), ano_embutido, proxima) {
                ("guerras secretas", _, Some(ano)) if eh_ano(ano) => {
                    format!("Guerras Secretas ({ano})")
                }
                ("guerras secretas", _, Some("II")) => "Guerras Secretas II".into(),
                ("guerra civil", _, Some("II")) => "Guerra Civil II".into(),
                ("guerra civil ii", _, _) => "Guerra Civil II".into(),
                ("dia do julgamento", Some("2022"), _) => "Dia do Julgamento (2022)".into(),
                ("gala do clube do inferno", _, Some(proxima))
                    if extrair_ano(proxima).1.is_some() =>
                {
                    format!(
                        "Gala do Clube do Inferno ({})",
                        extrair_ano(proxima).1.unwrap_or_default()
                    )
                }
                _ => REVISAO
                    .sagas
                    .get(&chave_base)
                    .map(|saga| {
                        if let Some(ano) = ano_embutido
                            && !saga.ends_with(')')
                            && matches!(
                                chave_base.as_str(),
                                "guerras secretas"
                                    | "inferno"
                                    | "heróis renascem"
                                    | "invasão secreta"
                                    | "era do apocalipse"
                            )
                        {
                            return format!("{saga} ({ano})");
                        }
                        saga.clone()
                    })
                    .unwrap_or_default(),
            };
        }
        if eh_ano(base) {
            ano = Some(base);
        } else if let Some(rotulo) = sufixo_edicao(&chave_base) {
            complemento = Some(rotulo);
            ano = ano_embutido.or(ano);
        } else if matches!(
            chave_base.as_str(),
            "anuais" | "anuais e especiais" | "especiais"
        ) {
            complemento = Some(bonito);
        } else if matches!(chave_base.as_str(), "i" | "ii")
            && matches!(chave(&obra).as_str(), "guerra civil" | "guerras secretas")
        {
            if chave_base == "ii" {
                obra.push_str(" II");
            }
        } else if !matches!(
            chave_base.as_str(),
            "tie-in" | "tie-ins" | "prólogo" | "prelúdio"
        ) && !chave_base.starts_with("zonas de guerra")
            && chave_base != "bem-vindo ao mundo-de-batalha"
            && !(pos > 1
                && familia == "Guerras Secretas"
                && matches!(
                    chave_base.as_str(),
                    "últimos dias" | "mundo de guerra" | "tudo morre?"
                ))
        {
            obra = REVISAO
                .subseries
                .get(&format!("{} > {chave_base}", chave(&familia)))
                .cloned()
                .unwrap_or(bonito);
            ano = ano_embutido;
            complemento = None;
        }
    }
    let mut serie = obra.clone();
    if let Some(ano) = ano {
        serie.push_str(&format!(" ({ano})"));
    }
    if let Some(rotulo) = complemento {
        serie.push_str(&format!(" — {rotulo}"));
    }
    if saga == "Guerras Secretas (2015)" && obra != "Guerras Secretas" {
        serie.push_str(" — Guerras Secretas (2015)");
    }
    Pasta { obra, serie, saga }
}

fn nome_arquivo(arquivo: &str) -> String {
    let mut nome = arquivo.trim();
    if let Some(base) = nome.strip_suffix("pdf")
        && base
            .trim_end_matches([';', ' '])
            .ends_with(|c: char| c.is_ascii_digit())
    {
        nome = base.trim_end_matches([';', ' ']);
    }
    while let Some((base, ext)) = nome.rsplit_once('.') {
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "pdf"
                | "cbz"
                | "cbr"
                | "cbt"
                | "zip"
                | "rar"
                | "7z"
                | "epub"
                | "mobi"
                | "azw3"
                | "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "url"
                | "txt"
                | "docx"
        ) {
            break;
        }
        nome = base.trim_end();
    }
    while let Some((base, sufixo)) = nome.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        let sufixo = sufixo.to_lowercase();
        if matches!(sufixo.as_str(), "1" | "2" | "3" | "cópia" | "digital")
            || sufixo.starts_with("mk-")
            || sufixo.starts_with("mk -")
            || sufixo.starts_with("scan ")
        {
            nome = base.trim_end();
        } else {
            break;
        }
    }
    tipografia(nome)
}

fn numero_por_prefixo<'a>(nome: &'a str, prefixo: &str) -> Option<(String, &'a str)> {
    if prefixo.is_empty() || chave(nome.get(..prefixo.len())?) != chave(prefixo) {
        return None;
    }
    let resto = nome.get(prefixo.len()..)?;
    if !resto.starts_with([' ', '.', '#']) {
        return None;
    }
    let resto = resto.trim_start_matches([' ', '.', '#']);
    let marcador = resto.split([' ', '.']).next().unwrap_or_default();
    let resto = if marcador.len() <= 3
        && marcador
            .to_ascii_lowercase()
            .strip_prefix('v')
            .and_then(numero_de)
            .is_some()
    {
        resto[marcador.len()..].trim_start_matches([' ', '.', '#'])
    } else {
        resto
    };
    let fim = resto
        .find([' ', '.', '-', '–', '—', '|'])
        .unwrap_or(resto.len());
    let numero = numero_de(resto.get(..fim)?)?;
    Some((
        numero,
        resto[fim..].trim_start_matches([' ', '.', '-', '–', '—', '|']),
    ))
}

fn nome_edicao(nome: &str, pasta: &Pasta) -> (String, String) {
    let por_serie = |numero: &str| {
        if pasta.obra.is_empty() {
            format!("Edição #{numero}")
        } else {
            format!("{} #{numero}", pasta.obra)
        }
    };
    if let Some(titulo) = REVISAO
        .edicoes
        .get(&format!("{} > {}", chave(&pasta.obra), chave(nome)))
    {
        return (titulo.clone(), String::new());
    }
    for prefixo in ["Capítulo", "Capitulo", "Edição", "Edicao", "Issue"] {
        if let Some((numero, detalhe)) = numero_por_prefixo(nome, prefixo) {
            let titulo = por_serie(&numero);
            return if detalhe.is_empty() {
                (titulo, numero)
            } else {
                let detalhe = formatar_nome(detalhe);
                let separador = if detalhe.starts_with(['(', '[']) {
                    " "
                } else {
                    " — "
                };
                (format!("{titulo}{separador}{detalhe}"), numero)
            };
        }
    }
    for especial in ["Anual", "Especial", "Extra"] {
        if nome.eq_ignore_ascii_case(especial)
            || numero_por_prefixo(nome, especial).is_some()
            || nome
                .get(..especial.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(especial))
                && nome[especial.len()..].trim_start().starts_with('(')
        {
            let nome = formatar_nome(nome);
            return if pasta.obra.is_empty() {
                (nome, String::new())
            } else {
                (format!("{} — {nome}", pasta.obra), String::new())
            };
        }
    }
    if let Some(numero) = numero_de(nome) {
        return (por_serie(&numero), numero);
    }
    if pasta.saga == "Guerras Secretas (2015)"
        && let Some((ordem, parte)) = nome.split_once(['-', ' '])
        && ordem.len() == 3
        && let Some(ordem) = numero_de(ordem)
    {
        let sufixo = parte.rsplit(['-', ' ']).next().unwrap_or_default();
        if sufixo.len() == 3
            && let Some(numero) = numero_de(sufixo).filter(|n| n != "0")
        {
            return (por_serie(&numero), numero);
        }
        return (format!("{} — Leitura {ordem}", pasta.obra), String::new());
    }
    let nome = if pasta.saga.starts_with("Guerras Secretas") || pasta.saga == "Rei de Preto" {
        cortar_ordem(nome)
    } else {
        nome
    };
    let nome = if nome.contains('.') && nome.split_whitespace().count() < 2 {
        let chave = nome.to_lowercase();
        let prefixo = if chave.starts_with("black.panther.") && pasta.obra == "Pantera Negra" {
            Some("black.panther.")
        } else {
            None
        };
        if let Some(prefixo) = prefixo {
            let resto = &nome[prefixo.len()..];
            if let Some((_, numero)) = resto.rsplit_once('.')
                && let Some(numero) = numero_de(numero)
            {
                return (por_serie(&numero), numero);
            }
        }
        nome.replace('.', " ")
    } else {
        nome.to_owned()
    };
    let prefixos = [pasta.obra.as_str(), "Os Vingadores"];
    let prefixos = if pasta.obra == "Fabulosos Vingadores" {
        &prefixos[..]
    } else {
        &prefixos[..1]
    };
    for prefixo in prefixos {
        if let Some((numero, sufixo)) = numero_por_prefixo(&nome, prefixo) {
            let titulo = format!("{} #{numero}", formatar_nome(prefixo));
            let sufixo = formatar_nome(sufixo);
            return (
                if sufixo.is_empty() {
                    titulo
                } else if sufixo.starts_with('(') {
                    format!("{titulo} {sufixo}")
                } else {
                    format!("{titulo} — {sufixo}")
                },
                numero,
            );
        }
    }
    let titulo = formatar_nome(&nome);
    (
        if titulo.is_empty() {
            pasta.obra.clone()
        } else {
            titulo
        },
        String::new(),
    )
}
