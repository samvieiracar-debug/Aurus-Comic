use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};

use crate::metadados::{Atribuicao, EdicaoExterna, FichaGcd, ResumoEdicao, data_xml};

#[derive(Clone)]
pub struct CatalogoLocal(PathBuf);

const COLUNAS: &str = "i.id,s.name,i.number,i.key_date,s.year_began,s.publisher,s.language";

impl CatalogoLocal {
    pub fn novo(pasta_dados: &Path) -> Self {
        Self(pasta_dados.join("metadados").join("gcd.sqlite"))
    }

    pub fn disponivel(&self) -> bool {
        self.0.is_file()
    }

    fn abrir(&self) -> rusqlite::Result<Connection> {
        Connection::open_with_flags(&self.0, OpenFlags::SQLITE_OPEN_READ_ONLY)
    }

    pub fn ficha(&self, id: u64) -> rusqlite::Result<FichaGcd> {
        let caminho = self.0.with_file_name("gcd-detalhes.sqlite");
        if !caminho.is_file() {
            return Ok(FichaGcd::default());
        }
        let conexao = Connection::open_with_flags(caminho, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let ficha: Option<String> = conexao
            .query_row(
                "SELECT details FROM issue_details WHERE gcd_id=?1",
                [id],
                |linha| linha.get(0),
            )
            .optional()?;
        Ok(ficha
            .and_then(|ficha| serde_json::from_str(&ficha).ok())
            .unwrap_or_default())
    }

    pub fn datar_edicoes(&self, edicoes: &mut [Value]) -> rusqlite::Result<()> {
        let mut conexao = self.abrir()?;
        let leitura = conexao.transaction()?;
        let mut consulta = leitura
            .prepare("SELECT on_sale_date,key_date,number,series_id FROM issue WHERE id=?1")?;
        let mut edicoes_com_id: Vec<_> = edicoes
            .iter_mut()
            .filter_map(|edicao| edicao["release_gcd_id"].as_u64().map(|id| (id, edicao)))
            .collect();
        edicoes_com_id.sort_unstable_by_key(|(id, _)| *id);
        for (id, edicao) in edicoes_com_id {
            let dados = consulta
                .query_row([id], |linha| {
                    Ok((
                        linha.get::<_, Option<String>>(0)?,
                        linha.get::<_, Option<String>>(1)?,
                        linha.get::<_, String>(2)?,
                        linha.get::<_, u64>(3)?,
                    ))
                })
                .optional()?;
            if let Some((lancamento, capa, numero, serie)) = dados {
                edicao["release_series_id"] = json!(serie);
                edicao["release_number"] = json!(numero);
                let lancamento = lancamento.as_deref().and_then(data_gcd);
                let capa = capa.as_deref().and_then(data_gcd);
                let usar_capa = match (&lancamento, &capa) {
                    (Some(lancamento), Some(capa)) => {
                        capa.starts_with(lancamento.as_str()) && capa.len() > lancamento.len()
                    }
                    (None, Some(_)) => true,
                    _ => false,
                };
                let fonte = if usar_capa { "cover" } else { "on_sale" };
                if let Some(data) = if usar_capa { capa } else { lancamento } {
                    edicao["release_date"] = json!(data);
                    edicao["release_date_source"] = json!(fonte);
                }
            }
        }
        Ok(())
    }

    pub fn buscar(
        &self,
        nome: &str,
        numero: &str,
        brasil: bool,
        ano: Option<u16>,
    ) -> rusqlite::Result<Vec<ResumoEdicao>> {
        let conexao = self.abrir()?;
        let chave = chave_serie(nome);
        if chave.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = conexao.prepare(&format!(
            "SELECT {COLUNAS}
             FROM series s JOIN issue i ON i.series_id=s.id
             WHERE s.name_key LIKE ?1 AND (?2='' OR i.number=?2)
               AND (NOT ?3 OR s.language='pt') AND (?4 IS NULL OR s.year_began=?4)
             ORDER BY s.name_key<>?5,s.language<>'pt',s.year_began DESC,i.id LIMIT 40"
        ))?;
        stmt.query_map(
            params![format!("{chave}%"), numero, brasil, ano, chave],
            |r| {
                let item = edicao(r)?;
                let ano: Option<u16> = r.get(4)?;
                let editora: String = r.get(5)?;
                let idioma: String = r.get(6)?;
                let contexto = [
                    ano.map(|ano| ano.to_string()).unwrap_or_default(),
                    editora,
                    idioma,
                ]
                .into_iter()
                .filter(|parte| !parte.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
                Ok(ResumoEdicao {
                    id: item.gcd_id.unwrap_or_default(),
                    title: item.title,
                    series: format!("{} ({contexto})", item.series),
                    number: item.number,
                    cover_date: item.cover_date,
                    gcd_id: item.gcd_id,
                })
            },
        )?
        .collect()
    }

    pub fn edicao(&self, id: u64) -> rusqlite::Result<Option<EdicaoExterna>> {
        self.abrir()?
            .query_row(
                &format!(
                    "SELECT {COLUNAS} FROM issue i JOIN series s ON s.id=i.series_id WHERE i.id=?1"
                ),
                [id],
                edicao,
            )
            .optional()
    }

    pub fn vinculos_exatos(
        &self,
        arquivos: Vec<(i64, String, String, String)>,
    ) -> rusqlite::Result<Vec<(i64, EdicaoExterna)>> {
        let conexao = self.abrir()?;
        let mut stmt = conexao.prepare(&format!(
            "SELECT {COLUNAS} FROM series s JOIN issue i ON i.series_id=s.id
             WHERE s.name_key=?1 AND s.year_began=?2 AND i.number=?3
               AND s.language IN ('pt','en')
               AND (s.language='pt' OR s.publisher='Marvel') LIMIT 2"
        ))?;
        let mut encontrados = Vec::new();
        for (id, arquivo, pasta, formato) in arquivos {
            let Some((serie, ano, numero)) = identificar(&arquivo, &pasta, &formato) else {
                continue;
            };
            let itens = stmt
                .query_map(params![chave_serie(serie), ano, numero], edicao)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if let [item] = itens.as_slice() {
                encontrados.push((id, item.clone()));
            }
        }
        Ok(encontrados)
    }
}

fn data_gcd(valor: &str) -> Option<String> {
    let mut partes = valor.split('-');
    let ano = partes.next()?.trim();
    if ano.len() != 4 {
        return None;
    }
    data_xml(
        ano,
        partes.next().unwrap_or(""),
        partes.next().unwrap_or(""),
    )
}

fn edicao(r: &rusqlite::Row<'_>) -> rusqlite::Result<EdicaoExterna> {
    let id: u64 = r.get(0)?;
    let serie: String = r.get(1)?;
    let numero: String = r.get(2)?;
    let data: Option<String> = r.get(3)?;
    let cover_date = data.as_deref().and_then(data_gcd);
    let url = format!("https://www.comics.org/issue/{id}/");
    Ok(EdicaoExterna {
        provider: "gcd-local".into(),
        external_id: id.to_string(),
        title: if numero.is_empty() {
            serie.clone()
        } else {
            format!("{serie} #{numero}")
        },
        series: serie,
        number: numero,
        description: String::new(),
        cover_date,
        source_url: url.clone(),
        cover_url: None,
        gcd_id: Some(id),
        attribution: vec![Atribuicao {
            source: "Grand Comics Database (CC BY-SA 4.0)".into(),
            url,
        }],
    })
}

fn chave_serie(nome: &str) -> String {
    let nome = nome.trim().to_lowercase();
    let nome = ["the ", "an ", "a "]
        .into_iter()
        .find_map(|prefixo| nome.strip_prefix(prefixo))
        .unwrap_or(&nome);
    nome.chars()
        .filter_map(|c| {
            Some(match c {
                'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
                'ú' | 'ù' | 'û' | 'ü' => 'u',
                'ç' => 'c',
                'ñ' => 'n',
                c if c.is_alphanumeric() => c,
                _ => return None,
            })
        })
        .collect()
}

fn identificar<'a>(arquivo: &str, pasta: &'a str, formato: &str) -> Option<(&'a str, u16, String)> {
    let mut partes = pasta.rsplit(" / ").map(str::trim);
    let fim = partes.next()?;
    let (serie, ano) = if let Ok(ano) = fim.parse::<u16>() {
        (partes.next()?, ano)
    } else {
        let (serie, ano) = fim.strip_suffix(')')?.rsplit_once(" (")?;
        (serie, ano.parse().ok()?)
    };
    if !(1930..=2100).contains(&ano) {
        return None;
    }
    let arquivo = arquivo
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case(formato))
        .map_or(arquivo, |(nome, _)| nome)
        .trim()
        .to_lowercase();
    let numero = arquivo
        .strip_prefix("capítulo ")
        .or_else(|| arquivo.strip_prefix("capitulo "))?;
    let numero: u32 = numero.trim().parse().ok()?;
    Some((serie, ano, numero.to_string()))
}
