use std::{
    collections::HashMap,
    env, fmt, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use reqwest::{Client, RequestBuilder, Url, redirect};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Digest;

const METRON_EDICOES: &str = "https://metron.cloud/api/issue/";
const GCD_SERIES: &str = "https://www.comics.org/api/v2/series/";
const GCD_EDICOES: &str = "https://www.comics.org/api/v2/issues/";
const OPEN_LIBRARY: &str = "https://openlibrary.org/api/books";
const MAX_RESPOSTA: usize = 2 * 1024 * 1024;
const MAX_CAPA: usize = 5 * 1024 * 1024;

pub struct Metadados {
    cliente: Client,
    metron_auth: Option<HeaderValue>,
    gcd_auth: Option<HeaderValue>,
    metron_capas: bool,
    gcd_capas: bool,
    open_library_capas: bool,
    capas_gcd: Mutex<HashMap<u64, Url>>,
    cache: PathBuf,
    gcd_consulta: tokio::sync::Mutex<Consulta>,
    metron_consulta: tokio::sync::Mutex<Consulta>,
    open_library_consulta: tokio::sync::Mutex<Consulta>,
}

#[derive(Default)]
struct Consulta {
    proxima: Option<tokio::time::Instant>,
    limite_ate: Option<tokio::time::Instant>,
}

#[derive(Debug)]
pub struct MetadadosError {
    status: StatusCode,
    mensagem: String,
    tentar_em: Option<HeaderValue>,
}

impl MetadadosError {
    fn novo(status: StatusCode, mensagem: impl Into<String>) -> Self {
        Self {
            status,
            mensagem: mensagem.into(),
            tentar_em: None,
        }
    }
}

impl fmt::Display for MetadadosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mensagem)
    }
}

impl std::error::Error for MetadadosError {}

impl IntoResponse for MetadadosError {
    fn into_response(self) -> Response {
        let mut resposta = (
            self.status,
            Json(serde_json::json!({ "error": self.mensagem })),
        )
            .into_response();
        if let Some(tentar_em) = self.tentar_em {
            resposta
                .headers_mut()
                .insert(header::RETRY_AFTER, tentar_em);
        }
        resposta
    }
}

#[derive(Serialize)]
pub struct ResumoEdicao {
    pub id: u64,
    pub title: String,
    pub series: String,
    pub number: String,
    pub cover_date: Option<String>,
    pub gcd_id: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Atribuicao {
    pub source: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EdicaoExterna {
    pub provider: String,
    pub external_id: String,
    pub title: String,
    pub series: String,
    pub number: String,
    pub description: String,
    pub cover_date: Option<String>,
    pub source_url: String,
    pub cover_url: Option<String>,
    pub gcd_id: Option<u64>,
    #[serde(default)]
    pub attribution: Vec<Atribuicao>,
}

#[derive(Deserialize)]
struct Pagina<T> {
    results: Vec<T>,
}

#[derive(Deserialize)]
struct DadosMetron {
    id: u64,
    series: SerieReferencia,
    number: String,
    issue: Option<String>,
    title: Option<String>,
    cover_date: Option<String>,
    desc: Option<String>,
    image: Option<String>,
    gcd_id: Option<u64>,
    resource_url: Option<String>,
    #[serde(default)]
    attribution: Vec<Atribuicao>,
}

#[derive(Deserialize)]
struct SerieReferencia {
    id: u64,
    name: String,
    year_began: Option<u16>,
    country: Option<String>,
}

#[derive(Deserialize)]
struct DadosGcd {
    id: u64,
    series: SerieReferencia,
    number: String,
    title: String,
    descriptor: String,
    publication_date: String,
    key_date: String,
    cover_url: Option<String>,
    #[serde(default)]
    stories: Vec<HistoriaGcd>,
}

#[derive(Deserialize)]
struct HistoriaGcd {
    #[serde(rename = "type")]
    tipo: TipoHistoria,
    title: Option<String>,
    synopsis: Option<String>,
    #[serde(default)]
    script: Vec<String>,
    #[serde(default)]
    pencils: Vec<String>,
    #[serde(default)]
    inks: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct FichaGcd {
    pub description: String,
    pub writers: Vec<String>,
    pub artists: Vec<String>,
    pub stories: Vec<String>,
    pub source: Option<String>,
    pub release_date: Option<String>,
    pub release_date_source: Option<String>,
}

impl FichaGcd {
    pub fn completar(&mut self, outra: Self) {
        if self.description.is_empty() {
            self.description = outra.description;
        }
        if self.writers.is_empty() {
            self.writers = outra.writers;
        }
        if self.artists.is_empty() {
            self.artists = outra.artists;
        }
        if self.stories.is_empty() {
            self.stories = outra.stories;
        }
        if self.release_date.is_none() {
            self.release_date = outra.release_date;
            self.release_date_source = outra.release_date_source;
        }
    }
}

#[derive(Deserialize)]
struct TipoHistoria {
    id: u64,
}

#[derive(Deserialize)]
struct LivroOpenLibrary {
    key: String,
    title: String,
    subtitle: Option<String>,
    publish_date: Option<String>,
    cover: Option<CapaOpenLibrary>,
}

#[derive(Deserialize)]
struct CapaOpenLibrary {
    medium: Option<String>,
}

impl Metadados {
    pub fn new(dados: &Path) -> Result<Self, MetadadosError> {
        let cliente = Client::builder()
            .redirect(redirect::Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .user_agent(concat!("EstanteHQ/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| {
                MetadadosError::novo(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Não foi possível iniciar a conexão com os catálogos.",
                )
            })?;
        Ok(Self {
            cliente,
            metron_auth: credencial(
                "Bearer",
                "ESTANTEHQ_METRON_TOKEN",
                "ESTANTEHQ_METRON_TOKEN_FILE",
            ),
            gcd_auth: credencial("Token", "ESTANTEHQ_GCD_TOKEN", "ESTANTEHQ_GCD_TOKEN_FILE"),
            metron_capas: capas_habilitadas("ESTANTEHQ_METRON_CAPAS"),
            gcd_capas: capas_habilitadas("ESTANTEHQ_GCD_CAPAS"),
            open_library_capas: capas_habilitadas("ESTANTEHQ_OPEN_LIBRARY_CAPAS"),
            capas_gcd: Mutex::new(HashMap::new()),
            cache: dados.join("metadados").join("consultas"),
            gcd_consulta: Default::default(),
            metron_consulta: Default::default(),
            open_library_consulta: Default::default(),
        })
    }

    pub fn metron_configurado(&self) -> bool {
        self.metron_auth.is_some()
    }

    pub async fn buscar(
        &self,
        series: &str,
        number: &str,
    ) -> Result<Vec<ResumoEdicao>, MetadadosError> {
        let (series, number) = validar_busca(series, number)?;
        let mut consulta = self
            .cliente
            .get(METRON_EDICOES)
            .query(&[("series_name", series)]);
        if !number.is_empty() {
            consulta = consulta.query(&[("number", number)]);
        }
        let pagina: Pagina<DadosMetron> = self.json(consulta, Some(self.metron_auth()?)).await?;
        Ok(pagina
            .results
            .into_iter()
            .map(|item| ResumoEdicao {
                id: item.id,
                title: item.titulo(),
                series: item.series.name,
                number: item.number,
                cover_date: item.cover_date,
                gcd_id: item.gcd_id.filter(|id| *id > 0),
            })
            .collect())
    }

    pub async fn edicao(&self, id: u64) -> Result<EdicaoExterna, MetadadosError> {
        validar_id(id)?;
        let endpoint = format!("{METRON_EDICOES}{id}/");
        let item: DadosMetron = self
            .json(self.cliente.get(&endpoint), Some(self.metron_auth()?))
            .await?;
        let title = item.titulo();
        let source_url = item
            .resource_url
            .filter(|url| {
                url_https(url).is_some_and(|u| {
                    u.host_str() == Some("metron.cloud") && u.path().starts_with("/issue/")
                })
            })
            .unwrap_or(endpoint);
        let attribution = item
            .attribution
            .into_iter()
            .filter(|credito| url_https(&credito.url).is_some())
            .collect();

        Ok(EdicaoExterna {
            provider: "metron".into(),
            external_id: item.id.to_string(),
            title,
            series: item.series.name,
            number: item.number,
            description: item.desc.unwrap_or_default(),
            cover_date: item.cover_date,
            source_url,
            cover_url: self
                .metron_capas
                .then_some(item.image)
                .flatten()
                .filter(|url| url_https(url).is_some_and(|u| host_capa(&u) == Some("metron"))),
            gcd_id: item.gcd_id.filter(|id| *id > 0),
            attribution,
        })
    }

    pub async fn buscar_gcd_filtrado(
        &self,
        series: &str,
        number: &str,
        country: Option<&str>,
        year: Option<u16>,
    ) -> Result<Vec<ResumoEdicao>, MetadadosError> {
        let (series, number) = validar_busca(series, number)?;
        let mut consulta = self.cliente.get(GCD_SERIES);
        if let Some(pais) = country.filter(|pais| !pais.is_empty()) {
            if pais.len() != 2 || !pais.bytes().all(|letra| letra.is_ascii_alphabetic()) {
                return Err(MetadadosError::novo(
                    StatusCode::BAD_REQUEST,
                    "Use um código de país como BR.",
                ));
            }
            consulta = consulta.query(&[("country", pais.to_ascii_lowercase())]);
        }
        if let Some(ano) = year {
            consulta = consulta.query(&[("year_began", ano)]);
        }

        let ranked = consulta
            .try_clone()
            .ok_or_else(catalogo_indisponivel)?
            .query(&[("search", series), ("page_size", "20")]);
        let resultado = self
            .json::<Pagina<SerieReferencia>>(ranked, self.gcd_auth.as_ref())
            .await;
        let mut pagina = match resultado {
            Err(erro) if erro.status == StatusCode::BAD_GATEWAY => {
                self.json(
                    consulta.query(&[("name", series), ("page_size", "75")]),
                    self.gcd_auth.as_ref(),
                )
                .await?
            }
            outro => outro?,
        };
        let procurada = series.to_lowercase();
        pagina.results.sort_by_key(|serie| {
            let nome = serie.name.to_lowercase();
            (
                nome != procurada,
                !nome.starts_with(&procurada),
                serie.country.as_deref() != Some("br"),
            )
        });
        let mut resultados = Vec::new();
        for serie in pagina.results.into_iter().take(4) {
            let mut consulta = self
                .cliente
                .get(GCD_EDICOES)
                .query(&[("series", serie.id.to_string()), ("page_size", "20".into())]);
            if !number.is_empty() {
                consulta = consulta.query(&[("number", number)]);
            }
            let edicoes: Pagina<DadosGcd> = self.json(consulta, self.gcd_auth.as_ref()).await?;
            resultados.extend(edicoes.results.into_iter().map(|item| ResumoEdicao {
                id: item.id,
                title: item.titulo(),
                cover_date: item.data(),
                series: match (serie.year_began, serie.country.as_deref()) {
                    (Some(ano), Some(pais)) => {
                        format!("{} ({ano}, {})", item.series.name, pais.to_uppercase())
                    }
                    (Some(ano), None) => format!("{} ({ano})", item.series.name),
                    _ => item.series.name,
                },
                number: item.number,
                gcd_id: Some(item.id),
            }));
        }
        Ok(resultados)
    }

    pub async fn edicao_gcd(&self, id: u64) -> Result<EdicaoExterna, MetadadosError> {
        validar_id(id)?;
        let item = self.dados_gcd(id).await?;
        let source_url = format!("https://www.comics.org/issue/{}/", item.id);
        let attribution = vec![Atribuicao {
            source: "Grand Comics Database".into(),
            url: source_url.clone(),
        }];
        let cover_url = match self.gcd_capas {
            true => item
                .cover_url
                .as_deref()
                .and_then(url_https)
                .filter(|url| host_capa(url) == Some("gcd")),
            false => None,
        };
        if let Some(url) = &cover_url {
            self.guardar_capa_gcd(item.id, url);
        }
        Ok(EdicaoExterna {
            provider: "gcd".into(),
            external_id: item.id.to_string(),
            title: item.titulo(),
            cover_date: item.data(),
            series: item.series.name,
            number: item.number,
            description: item
                .stories
                .iter()
                .filter(|historia| historia.tipo.id == 19)
                .filter_map(|historia| historia.synopsis.as_deref())
                .map(str::trim)
                .filter(|texto| !texto.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
            source_url,
            cover_url: cover_url.map(Into::into),
            gcd_id: Some(item.id),
            attribution,
        })
    }

    pub async fn ficha_gcd(&self, id: u64) -> Result<FichaGcd, MetadadosError> {
        validar_id(id)?;
        Ok(self.dados_gcd(id).await?.ficha())
    }

    pub async fn ficha_gcd_cacheada(&self, id: u64) -> Option<FichaGcd> {
        let arquivo = self.caminho_cache(&format!("{GCD_EDICOES}{id}/"));
        let info = tokio::fs::metadata(&arquivo).await.ok()?;
        if info.len() > MAX_RESPOSTA as u64 {
            return None;
        }
        let dados = tokio::fs::read(&arquivo).await.ok()?;
        let item: DadosGcd = serde_json::from_slice(&dados).ok()?;
        Some(item.ficha())
    }

    pub async fn buscar_open_library(
        &self,
        isbn: &str,
    ) -> Result<Vec<ResumoEdicao>, MetadadosError> {
        let isbn: String = isbn
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let valido = match isbn.len() {
            10 => {
                isbn.as_bytes()[..9].iter().all(u8::is_ascii_digit)
                    && (isbn.as_bytes()[9].is_ascii_digit() || isbn.ends_with('X'))
            }
            13 => {
                (isbn.starts_with("978") || isbn.starts_with("979"))
                    && isbn.bytes().all(|b| b.is_ascii_digit())
            }
            _ => false,
        };
        if !valido {
            return Err(MetadadosError::novo(
                StatusCode::BAD_REQUEST,
                "Informe um ISBN-10 ou ISBN-13.",
            ));
        }
        let Some(livro) = self.livro_open_library(&format!("ISBN:{isbn}")).await? else {
            return Ok(Vec::new());
        };
        let id = livro.id().ok_or_else(catalogo_indisponivel)?;
        Ok(vec![ResumoEdicao {
            id,
            title: livro.titulo(),
            series: "Open Library".into(),
            number: String::new(),
            cover_date: livro.publish_date,
            gcd_id: None,
        }])
    }

    pub async fn edicao_open_library(&self, id: u64) -> Result<EdicaoExterna, MetadadosError> {
        validar_id(id)?;
        let livro = self
            .livro_open_library(&format!("OLID:OL{id}M"))
            .await?
            .filter(|livro| livro.id() == Some(id))
            .ok_or_else(|| {
                MetadadosError::novo(StatusCode::NOT_FOUND, "Edição ausente na Open Library.")
            })?;
        let cover_date = livro.publish_date.as_deref().and_then(|data| {
            let mut partes = data.split('-');
            data_xml(
                partes.next()?,
                partes.next().unwrap_or("00"),
                partes.next().unwrap_or("00"),
            )
            .or_else(|| {
                data.split_whitespace()
                    .last()
                    .and_then(|ano| data_xml(ano, "00", "00"))
            })
        });
        let source_url = format!("https://openlibrary.org/books/OL{id}M");
        Ok(EdicaoExterna {
            provider: "open-library".into(),
            external_id: id.to_string(),
            title: livro.titulo(),
            series: String::new(),
            number: String::new(),
            description: String::new(),
            cover_date,
            cover_url: livro.cover.and_then(|capa| {
                let url = url_https(&capa.medium?)?;
                (self.open_library_capas && host_capa(&url) == Some("open-library"))
                    .then(|| url.to_string())
            }),
            source_url,
            gcd_id: None,
            attribution: Vec::new(),
        })
    }

    async fn livro_open_library(
        &self,
        chave: &str,
    ) -> Result<Option<LivroOpenLibrary>, MetadadosError> {
        let mut registros: HashMap<String, LivroOpenLibrary> = self
            .json(
                self.cliente.get(OPEN_LIBRARY).query(&[
                    ("bibkeys", chave),
                    ("format", "json"),
                    ("jscmd", "data"),
                ]),
                None,
            )
            .await?;
        Ok(registros.remove(chave))
    }

    pub fn importar_xml(xml: &str) -> Result<EdicaoExterna, MetadadosError> {
        if xml.len() > 128 * 1024 {
            return Err(MetadadosError::novo(
                StatusCode::PAYLOAD_TOO_LARGE,
                "O XML de metadados deve ter até 128 KB.",
            ));
        }
        let doc = roxmltree::Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 20_000,
                ..Default::default()
            },
        )
        .map_err(|_| {
            MetadadosError::novo(
                StatusCode::BAD_REQUEST,
                "O arquivo de metadados XML é inválido.",
            )
        })?;
        let raiz = doc.root_element();
        let (provider, serie, titulo, cover_date, fonte) = match raiz.tag_name().name() {
            "ComicInfo" => (
                "comicinfo",
                texto_xml(raiz, "Series"),
                texto_xml(raiz, "Title"),
                data_xml(
                    texto_xml(raiz, "Year"),
                    texto_xml(raiz, "Month"),
                    texto_xml(raiz, "Day"),
                ),
                texto_xml(raiz, "Web")
                    .split_whitespace()
                    .find_map(url_https),
            ),
            "MetronInfo" => {
                let serie = filho_xml(raiz, "Series")
                    .map(|serie| texto_xml(serie, "Name"))
                    .unwrap_or_default();
                let texto_data = texto_xml(raiz, "CoverDate");
                let data = texto_data.get(..10).and_then(|data| {
                    let mut partes = data.split('-');
                    data_xml(partes.next()?, partes.next()?, partes.next()?)
                });
                let url = filho_xml(raiz, "URLs").and_then(|urls| {
                    let validos = urls
                        .children()
                        .filter(|url| url.has_tag_name("URL"))
                        .filter_map(|url| Some((url, url_https(url.text()?.trim())?)));
                    validos
                        .clone()
                        .find(|(url, _)| matches!(url.attribute("primary"), Some("true" | "1")))
                        .or_else(|| validos.into_iter().next())
                        .map(|(_, url)| url)
                });
                (
                    "metroninfo",
                    serie,
                    texto_xml(raiz, "CollectionTitle"),
                    data,
                    url,
                )
            }
            _ => {
                return Err(MetadadosError::novo(
                    StatusCode::BAD_REQUEST,
                    "Envie um arquivo ComicInfo.xml ou MetronInfo.xml.",
                ));
            }
        };
        if serie.is_empty() && titulo.is_empty() {
            return Err(MetadadosError::novo(
                StatusCode::BAD_REQUEST,
                "Preencha o título ou o nome da série no XML.",
            ));
        }

        let number = texto_xml(raiz, "Number");
        let titulo = match (titulo.is_empty(), number.is_empty()) {
            (false, _) => titulo.to_string(),
            (true, false) => format!("{serie} #{number}"),
            (true, true) => serie.to_string(),
        };
        let ids = filho_xml(raiz, "IDS").filter(|_| provider == "metroninfo");
        let gcd_id = id_xml(ids, "Grand Comics Database").or_else(|| {
            let url = fonte.as_ref()?;
            match url.host_str()? {
                "www.comics.org" | "comics.org" => url
                    .path()
                    .strip_prefix("/issue/")?
                    .trim_end_matches('/')
                    .parse::<u64>()
                    .ok()
                    .filter(|id| validar_id(*id).is_ok()),
                _ => None,
            }
        });
        let external_id = id_xml(ids, "Metron")
            .map(|id| format!("metron:{id}"))
            .or_else(|| gcd_id.map(|id| format!("gcd:{id}")))
            .unwrap_or_else(|| hex::encode(sha2::Sha256::digest(xml.as_bytes())));
        let source_url = fonte
            .map(|url| url.to_string())
            .or_else(|| gcd_id.map(|id| format!("https://www.comics.org/issue/{id}/")))
            .unwrap_or_default();

        Ok(EdicaoExterna {
            provider: provider.into(),
            external_id,
            title: titulo,
            series: serie.into(),
            number: number.into(),
            description: texto_xml(raiz, "Summary").into(),
            cover_date,
            source_url,
            cover_url: None,
            gcd_id,
            attribution: Vec::new(),
        })
    }

    pub async fn capa(&self, url: &str) -> Result<Response, MetadadosError> {
        let url = url_https(url).ok_or_else(capa_indisponivel)?;
        if !matches!(host_capa(&url), Some("metron") if self.metron_capas)
            && !matches!(host_capa(&url), Some("gcd") if self.gcd_capas)
            && !matches!(host_capa(&url), Some("open-library") if self.open_library_capas)
        {
            return Err(capa_indisponivel());
        }

        let imagem = self
            .cliente
            .get(url)
            .header(header::ACCEPT, "image/jpeg, image/png, image/webp")
            .send()
            .await
            .map_err(|_| capa_indisponivel())?;
        if !imagem.status().is_success() {
            return Err(capa_indisponivel());
        }
        let tipo = match imagem
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
        {
            Some("image/jpeg") => "image/jpeg",
            Some("image/png") => "image/png",
            Some("image/webp") => "image/webp",
            _ => return Err(capa_indisponivel()),
        };
        let dados = ler_limite(imagem, MAX_CAPA)
            .await
            .map_err(|_| capa_indisponivel())?;
        if !imagem_compativel(tipo, &dados) {
            return Err(capa_indisponivel());
        }
        Ok((
            [
                (header::CONTENT_TYPE, tipo),
                (header::CACHE_CONTROL, "private, max-age=21600"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            dados,
        )
            .into_response())
    }

    pub async fn capa_gcd(&self, id: u64, url: &str) -> Result<Response, MetadadosError> {
        if !self.gcd_capas {
            return Err(capa_indisponivel());
        }
        validar_id(id)?;

        let guardada = self
            .capas_gcd
            .lock()
            .ok()
            .and_then(|capas| capas.get(&id).cloned());
        let disponivel = guardada
            .filter(capa_gcd_vigente)
            .or_else(|| url_https(url).filter(capa_gcd_vigente));
        if let Some(url) = disponivel {
            return self.capa(url.as_str()).await;
        }

        let nova = self
            .dados_gcd(id)
            .await?
            .cover_url
            .as_deref()
            .and_then(url_https)
            .filter(capa_gcd_vigente)
            .ok_or_else(capa_indisponivel)?;
        self.guardar_capa_gcd(id, &nova);
        self.capa(nova.as_str()).await
    }

    async fn dados_gcd(&self, id: u64) -> Result<DadosGcd, MetadadosError> {
        self.json(
            self.cliente.get(format!("{GCD_EDICOES}{id}/")),
            self.gcd_auth.as_ref(),
        )
        .await
    }

    fn guardar_capa_gcd(&self, id: u64, url: &Url) {
        if let Ok(mut capas) = self.capas_gcd.lock() {
            capas.retain(|_, url| capa_gcd_vigente(url));
            if capas.len() < 128 {
                capas.insert(id, url.clone());
            }
        }
    }

    fn metron_auth(&self) -> Result<&HeaderValue, MetadadosError> {
        self.metron_auth.as_ref().ok_or_else(|| {
            MetadadosError::novo(
                StatusCode::SERVICE_UNAVAILABLE,
                "Configure o token pessoal do Metron para usar esse catálogo.",
            )
        })
    }

    fn caminho_cache(&self, url: &str) -> PathBuf {
        let chave = hex::encode(sha2::Sha256::digest(url.as_bytes()));
        self.cache.join(format!("{chave}.json"))
    }

    async fn json<T: DeserializeOwned>(
        &self,
        pedido: RequestBuilder,
        auth: Option<&HeaderValue>,
    ) -> Result<T, MetadadosError> {
        let mut pedido = pedido.header(header::ACCEPT, "application/json");
        if let Some(auth) = auth {
            pedido = pedido.header(header::AUTHORIZATION, auth.clone());
        }

        let pedido = pedido.build().map_err(|_| catalogo_indisponivel())?;
        let (portao, intervalo, validade) = match pedido.url().host_str() {
            Some("www.comics.org")
                if pedido.url().path().starts_with("/api/v2/issues/")
                    && pedido.url().path() != "/api/v2/issues/" =>
            {
                (&self.gcd_consulta, 0, 604_800)
            }
            Some("www.comics.org") => (&self.gcd_consulta, 0, 300),
            Some("metron.cloud") => (&self.metron_consulta, 0, 604_800),
            Some("openlibrary.org") => (&self.open_library_consulta, 1_100, 604_800),
            _ => return Err(catalogo_indisponivel()),
        };
        let arquivo = self.caminho_cache(pedido.url().as_str());
        let mut consulta = portao.lock().await;
        let cacheado = match tokio::fs::metadata(&arquivo).await {
            Ok(meta) if meta.len() <= MAX_RESPOSTA as u64 => tokio::fs::read(&arquivo)
                .await
                .ok()
                .and_then(|dados| serde_json::from_slice::<T>(&dados).ok())
                .map(|valor| {
                    (
                        valor,
                        meta.modified().ok().and_then(|data| data.elapsed().ok()),
                    )
                }),
            _ => None,
        };
        let velho = match cacheado {
            Some((valor, Some(idade))) if idade < Duration::from_secs(validade) => {
                return Ok(valor);
            }
            Some((valor, _)) => Some(valor),
            None => None,
        };
        if let Some(ate) = consulta.limite_ate
            && let Some(restante) = ate.checked_duration_since(tokio::time::Instant::now())
        {
            return velho.ok_or_else(|| limite_consultas(restante.as_secs().saturating_add(1)));
        }
        if let Some(proxima) = consulta.proxima {
            tokio::time::sleep_until(proxima).await;
        }
        consulta.proxima = Some(tokio::time::Instant::now() + Duration::from_millis(intervalo));
        let resposta = match self.cliente.execute(pedido).await {
            Ok(resposta) => resposta,
            Err(_) => return velho.ok_or_else(catalogo_indisponivel),
        };
        match resposta.status() {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND => {
                return Err(MetadadosError::novo(
                    StatusCode::NOT_FOUND,
                    "O catálogo não encontrou essa edição.",
                ));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(MetadadosError::novo(
                    StatusCode::BAD_GATEWAY,
                    "O catálogo recusou o acesso. Confira a credencial e as permissões do provedor.",
                ));
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let espera = resposta
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|valor| valor.to_str().ok())
                    .and_then(|valor| valor.parse::<u64>().ok())
                    .unwrap_or(1800)
                    .clamp(1, 86_400);
                consulta.limite_ate =
                    Some(tokio::time::Instant::now() + Duration::from_secs(espera));
                return velho.ok_or_else(|| limite_consultas(espera));
            }
            _ => return velho.ok_or_else(catalogo_indisponivel),
        }

        let dados = ler_limite(resposta, MAX_RESPOSTA).await?;
        let valor = serde_json::from_slice(&dados).map_err(|_| catalogo_indisponivel())?;
        if tokio::fs::create_dir_all(&self.cache).await.is_ok() {
            let temporario = arquivo.with_extension("tmp");
            if tokio::fs::write(&temporario, dados).await.is_ok() {
                let _ = tokio::fs::rename(temporario, arquivo).await;
            }
        }
        Ok(valor)
    }
}

fn acrescentar_unicos<'a>(
    destino: &mut Vec<String>,
    valores: impl IntoIterator<Item = &'a String>,
) {
    for valor in valores {
        let valor = valor.trim();
        if !matches!(valor, "" | "?" | "None" | "Unknown")
            && !destino.iter().any(|item| item == valor)
        {
            destino.push(valor.to_string());
        }
    }
}

impl LivroOpenLibrary {
    fn id(&self) -> Option<u64> {
        self.key
            .strip_prefix("/books/OL")?
            .strip_suffix('M')?
            .parse()
            .ok()
    }

    fn titulo(&self) -> String {
        match self
            .subtitle
            .as_deref()
            .filter(|sub| !sub.trim().is_empty())
        {
            Some(subtitulo) => format!("{} — {subtitulo}", self.title),
            None => self.title.clone(),
        }
    }
}

fn limite_consultas(segundos: u64) -> MetadadosError {
    let mut erro = MetadadosError::novo(
        StatusCode::TOO_MANY_REQUESTS,
        "Esta fonte atingiu o limite de consultas. As demais fontes continuam disponíveis.",
    );
    erro.tentar_em = HeaderValue::from_str(&segundos.to_string()).ok();
    erro
}

impl DadosMetron {
    fn titulo(&self) -> String {
        if let Some(titulo) = self
            .title
            .as_deref()
            .filter(|titulo| !titulo.trim().is_empty())
            .or(self.issue.as_deref())
        {
            return titulo.to_string();
        }
        match self.series.year_began {
            Some(ano) => format!("{} ({ano}) #{}", self.series.name, self.number),
            None => format!("{} #{}", self.series.name, self.number),
        }
    }
}

impl DadosGcd {
    fn ficha(&self) -> FichaGcd {
        let mut ficha = FichaGcd::default();
        let mut sinopses = Vec::new();
        for historia in self
            .stories
            .iter()
            .filter(|historia| historia.tipo.id == 19)
        {
            acrescentar_unicos(&mut sinopses, historia.synopsis.iter());
            acrescentar_unicos(&mut ficha.stories, historia.title.iter());
            acrescentar_unicos(&mut ficha.writers, &historia.script);
            acrescentar_unicos(
                &mut ficha.artists,
                historia.pencils.iter().chain(&historia.inks),
            );
        }
        ficha.description = sinopses.join("\n\n");
        ficha
    }

    fn titulo(&self) -> String {
        if self.title.trim().is_empty() {
            format!("{} #{}", self.series.name, self.descriptor)
        } else {
            self.title.clone()
        }
    }

    fn data(&self) -> Option<String> {
        // O GCD usa zeros para partes desconhecidas da data de capa.
        let data = self.key_date.trim().trim_end_matches("-00");
        if data
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit())
            && !data.starts_with("0000")
        {
            Some(data.to_string())
        } else if !self.publication_date.trim().is_empty() {
            Some(self.publication_date.clone())
        } else {
            None
        }
    }
}

fn filho_xml<'a, 'input>(
    no: roxmltree::Node<'a, 'input>,
    nome: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    no.children().find(|filho| filho.has_tag_name(nome))
}

fn texto_xml<'a>(no: roxmltree::Node<'a, '_>, nome: &str) -> &'a str {
    filho_xml(no, nome)
        .and_then(|filho| filho.text())
        .unwrap_or_default()
        .trim()
}

fn id_xml(ids: Option<roxmltree::Node<'_, '_>>, origem: &str) -> Option<u64> {
    ids?.children()
        .filter(|no| no.has_tag_name("ID") && no.attribute("source") == Some(origem))
        .filter_map(|no| no.text()?.trim().parse::<u64>().ok())
        .find(|id| validar_id(*id).is_ok())
}

pub(crate) fn data_xml(ano: &str, mes: &str, dia: &str) -> Option<String> {
    let ano = ano
        .parse::<u16>()
        .ok()
        .filter(|ano| (1..=9999).contains(ano))?;
    let Some(mes) = mes.parse::<u8>().ok().filter(|mes| (1..=12).contains(mes)) else {
        return Some(format!("{ano:04}"));
    };
    let ultimo_dia = match mes {
        2 if ano.is_multiple_of(4) && (!ano.is_multiple_of(100) || ano.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    match dia
        .parse::<u8>()
        .ok()
        .filter(|dia| (1..=ultimo_dia).contains(dia))
    {
        Some(dia) => Some(format!("{ano:04}-{mes:02}-{dia:02}")),
        None => Some(format!("{ano:04}-{mes:02}")),
    }
}

fn credencial(esquema: &str, env_token: &str, env_arquivo: &str) -> Option<HeaderValue> {
    let token = match env::var(env_token)
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        Some(token) => token,
        None => {
            let caminho = env::var_os(env_arquivo).filter(|value| !value.is_empty())?;
            match fs::read_to_string(caminho) {
                Ok(token) => token,
                Err(_) => {
                    eprintln!("Não foi possível ler o token configurado em {env_arquivo}.");
                    return None;
                }
            }
        }
    };
    let token = token.trim();
    if token.is_empty() || token.len() > 4096 || token.bytes().any(|byte| !byte.is_ascii_graphic())
    {
        eprintln!("O token de {env_token} tem um formato inválido.");
        return None;
    }
    let mut valor = HeaderValue::from_str(&format!("{esquema} {token}")).ok()?;
    valor.set_sensitive(true);
    Some(valor)
}

fn capas_habilitadas(nome: &str) -> bool {
    env::var(nome).is_ok_and(|valor| matches!(valor.trim(), "1" | "true"))
}

fn validar_busca<'a>(
    series: &'a str,
    number: &'a str,
) -> Result<(&'a str, &'a str), MetadadosError> {
    let series = series.trim();
    let number = number.trim().trim_start_matches('#').trim();
    if series.chars().count() < 2 || series.chars().count() > 160 || number.chars().count() > 50 {
        return Err(MetadadosError::novo(
            StatusCode::BAD_REQUEST,
            "Informe uma série com 2 a 160 caracteres e uma edição com até 50 caracteres.",
        ));
    }
    Ok((series, number))
}

fn validar_id(id: u64) -> Result<(), MetadadosError> {
    if id == 0 || id > i64::MAX as u64 {
        return Err(MetadadosError::novo(
            StatusCode::BAD_REQUEST,
            "Identificador de edição inválido.",
        ));
    }
    Ok(())
}

fn url_https(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn host_capa(url: &Url) -> Option<&'static str> {
    if url.fragment().is_some() {
        return None;
    }
    match url.host_str() {
        Some("static.metron.cloud") if url.path().starts_with("/media/issue/") => Some("metron"),
        Some("files1.comics.org") if url.path().starts_with("/img/gcd/covers_by_id/") => {
            Some("gcd")
        }
        Some("covers.openlibrary.org") if url.path().starts_with("/b/id/") => Some("open-library"),
        _ => None,
    }
}

fn capa_gcd_vigente(url: &Url) -> bool {
    if host_capa(url) != Some("gcd") {
        return false;
    }
    let Some((_, assinatura)) = url.query_pairs().find(|(nome, _)| nome == "verify") else {
        return true;
    };
    let agora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    assinatura
        .split_once('-')
        .and_then(|(tempo, _)| tempo.parse::<u64>().ok())
        .is_some_and(|vence| vence > agora + 60)
}

fn imagem_compativel(tipo: &str, dados: &[u8]) -> bool {
    match tipo {
        "image/jpeg" => dados.starts_with(&[0xff, 0xd8, 0xff]),
        "image/png" => dados.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/webp" => dados.starts_with(b"RIFF") && dados.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

async fn ler_limite(
    mut resposta: reqwest::Response,
    limite: usize,
) -> Result<Vec<u8>, MetadadosError> {
    if resposta
        .content_length()
        .is_some_and(|tamanho| tamanho > limite as u64)
    {
        return Err(catalogo_indisponivel());
    }
    let mut dados = Vec::new();
    while let Some(parte) = resposta
        .chunk()
        .await
        .map_err(|_| catalogo_indisponivel())?
    {
        if dados.len() + parte.len() > limite {
            return Err(catalogo_indisponivel());
        }
        dados.extend_from_slice(&parte);
    }
    Ok(dados)
}

fn catalogo_indisponivel() -> MetadadosError {
    MetadadosError::novo(
        StatusCode::BAD_GATEWAY,
        "Não foi possível consultar o catálogo agora.",
    )
}

fn capa_indisponivel() -> MetadadosError {
    MetadadosError::novo(StatusCode::NOT_FOUND, "Capa indisponível.")
}
