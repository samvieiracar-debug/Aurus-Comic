use std::{
    cell::Cell,
    collections::{HashSet, VecDeque},
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering as AtomicOrdering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use reqwest::{Client, RequestBuilder, Url};
use serde::Deserialize;
use tempfile::NamedTempFile;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Mutex, OwnedSemaphorePermit, Semaphore},
};
use zip::ZipArchive;

#[cfg(test)]
use {tokio::io::AsyncSeekExt, tokio_util::io::ReaderStream};

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const FILE_FIELDS: &str = "id,name,mimeType,driveId,size,version,modifiedTime,headRevisionId,sha256Checksum,webViewLink,trashed";
const FOLDER: &str = "application/vnd.google-apps.folder";
const SHORTCUT: &str = "application/vnd.google-apps.shortcut";
const MAX_STAGE: u64 = 256 * 1024 * 1024;
const STAGE_IDLE: Duration = Duration::from_secs(60);
const STAGE_LIFETIME: Duration = Duration::from_secs(300);
const MAX_IMAGE: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;
const BLOCK_SIZE: u64 = 256 * 1024;
const MAX_RANGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_METADATA: usize = 4 * 1024 * 1024;
const REVISION_TTL: Duration = Duration::from_secs(10);
const REVISION_LIMIT: usize = 128;
const REVISION_FIELDS: &str = "version,trashed,capabilities(canDownload),webContentLink";
const API_KEY_HEADER: &str = "x-goog-api-key";

pub enum Origem {
    DriveNaSessao {
        id: String,
        sessao: String,
    },
    #[cfg(test)]
    Local(PathBuf),
}

impl Origem {
    fn drive_id(&self) -> Option<&str> {
        match self {
            Self::DriveNaSessao { id, .. } => Some(id),
            #[cfg(test)]
            Self::Local(_) => None,
        }
    }

    fn session(&self) -> Option<&str> {
        match self {
            Self::DriveNaSessao { sessao, .. } => Some(sessao),
            #[cfg(test)]
            Self::Local(_) => None,
        }
    }
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct ProgressoScan {
    pub arquivos: usize,
    pub pastas: usize,
    pub ignoradas: usize,
}

struct PastaScan {
    id: String,
    caminho: String,
    drive_id: Option<String>,
}

pub struct ItemDrive {
    pub id: String,
    pub nome: String,
    pub pasta: String,
    pub formato: String,
    pub tamanho: Option<i64>,
    pub versao: String,
    pub chave_conteudo: Option<String>,
    pub url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcervoError {
    Configuracao,
    Permissao,
    Inexistente,
    Intervalo,
    SemIntervalos,
    Ocupado,
    TrafegoLimitado,
    Drive,
    Arquivo,
    Grande,
    Formato,
}

impl IntoResponse for AcervoError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Configuracao => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Configure a chave pública do Google Drive ou renove a autorização de leitura.",
            ),
            Self::Permissao => (
                StatusCode::FORBIDDEN,
                "O Google Drive não permite acessar este item.",
            ),
            Self::Inexistente => (StatusCode::NOT_FOUND, "Item ou página indisponível."),
            Self::Intervalo => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                "Intervalo de leitura inválido.",
            ),
            Self::SemIntervalos | Self::Drive => (
                StatusCode::BAD_GATEWAY,
                "O Google Drive não concluiu a leitura. Tente novamente.",
            ),
            Self::Ocupado => (
                StatusCode::SERVICE_UNAVAILABLE,
                "A leitura está temporariamente ocupada. Tente novamente.",
            ),
            Self::TrafegoLimitado => (
                StatusCode::TOO_MANY_REQUESTS,
                "O Google limitou temporariamente a entrega do arquivo. Você pode tentar abrir no Drive.",
            ),
            Self::Arquivo => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "O arquivo ou a página não pôde ser lido.",
            ),
            Self::Grande => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "O arquivo ou a página excede o limite de processamento.",
            ),
            Self::Formato => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Este formato precisa ser aberto no Google Drive.",
            ),
        };
        let mut response = (status, message).into_response();
        private_headers(response.headers_mut());
        response
    }
}

#[derive(Clone)]
pub struct Acervo(Arc<Estado>);

struct Estado {
    cliente: Client,
    auth: Option<Autorizar>,
    pastas: Vec<String>,
    arquivo_slots: Semaphore,
    stage_slot: Arc<Semaphore>,
    stage: Mutex<Option<CacheTemporario>>,
    revisoes: Mutex<VecDeque<Revisao>>,
    preparando: AtomicUsize,
}

#[derive(Clone)]
struct Revisao {
    id: String,
    versao: String,
    consultada: Instant,
    download: Option<Url>,
}

struct CacheTemporario {
    sessao: String,
    id: String,
    versao: String,
    usado: Instant,
    arquivo: Arc<ArquivoTemporario>,
}

struct ArquivoTemporario {
    arquivo: NamedTempFile,
    criado: Instant,
    _vaga: OwnedSemaphorePermit,
}

struct Preparacao<'a>(&'a AtomicUsize);

impl Drop for Preparacao<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, AtomicOrdering::Relaxed);
    }
}

#[derive(Deserialize)]
struct OAuth {
    client_id: String,
    client_secret: String,
    refresh_token: String,
}

enum Autorizar {
    ChavePublica(HeaderValue),
    AccessToken(String),
    Refresh {
        oauth: OAuth,
        token: Mutex<Option<TokenCache>>,
    },
}

struct TokenCache {
    valor: String,
    valido_ate: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntradaDrive {
    id: String,
    name: String,
    mime_type: String,
    drive_id: Option<String>,
    size: Option<String>,
    version: Option<String>,
    modified_time: Option<String>,
    head_revision_id: Option<String>,
    sha256_checksum: Option<String>,
    web_view_link: Option<String>,
    #[serde(default)]
    trashed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListaDrive {
    next_page_token: Option<String>,
    #[serde(default)]
    incomplete_search: bool,
    #[serde(default)]
    files: Vec<EntradaDrive>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersaoDrive {
    version: String,
    #[serde(default)]
    trashed: bool,
    capabilities: Option<CapacidadeDrive>,
    web_content_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapacidadeDrive {
    can_download: Option<bool>,
}

impl Acervo {
    pub fn new(dados: &Path) -> Result<Self, AcervoError> {
        let pastas = match fs::read_to_string(dados.join("pastas-drive.txt")) {
            Ok(valor) => ler_pastas(&valor)?,
            Err(erro) if erro.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(AcervoError::Configuracao),
        };
        Self::with_auth(carregar_credenciais()?, pastas)
    }

    fn with_auth(auth: Option<Autorizar>, pastas: Vec<String>) -> Result<Self, AcervoError> {
        let cliente = Client::builder()
            .https_only(true)
            .referer(false)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(25))
            .build()
            .map_err(|_| AcervoError::Configuracao)?;
        Ok(Self(Arc::new(Estado {
            cliente,
            auth,
            pastas,
            arquivo_slots: Semaphore::new(4),
            stage_slot: Arc::new(Semaphore::new(1)),
            stage: Mutex::new(None),
            revisoes: Mutex::new(VecDeque::new()),
            preparando: AtomicUsize::new(0),
        })))
    }

    pub fn drive_configured(&self) -> bool {
        self.0.auth.is_some() && self.pastas_configuradas()
    }

    pub fn pastas_configuradas(&self) -> bool {
        !self.0.pastas.is_empty()
    }

    pub fn drive_publico(&self) -> bool {
        matches!(self.0.auth, Some(Autorizar::ChavePublica(_)))
    }

    pub fn preparacoes_temporarias(&self) -> usize {
        self.0.preparando.load(AtomicOrdering::Relaxed)
    }

    pub fn com_chave_publica(&self, raw: &str) -> Result<Self, AcervoError> {
        Self::with_auth(
            Some(Autorizar::ChavePublica(api_key_header(raw)?)),
            self.0.pastas.clone(),
        )
    }

    pub async fn validar_pastas_publicas(&self) -> Result<(), AcervoError> {
        if !self.pastas_configuradas() {
            return Err(AcervoError::Configuracao);
        }
        for id in &self.0.pastas {
            let pasta: EntradaDrive = self.metadata(id, FILE_FIELDS).await?;
            if pasta.mime_type != FOLDER || pasta.id != *id || pasta.trashed {
                return Err(AcervoError::Drive);
            }
            let consulta = format!("'{id}' in parents and trashed = false");
            let resposta = self
                .get(self.0.cliente.get(FILES).query(&[
                    ("q", consulta.as_str()),
                    ("pageSize", "1"),
                    ("fields", "files(id)"),
                    ("supportsAllDrives", "true"),
                    ("includeItemsFromAllDrives", "true"),
                ]))
                .await?;
            let _: serde_json::Value = read_json(resposta).await?;
        }
        Ok(())
    }

    pub async fn scan(
        &self,
        mut notificar: impl FnMut(ProgressoScan) + Send,
    ) -> Result<Vec<ItemDrive>, AcervoError> {
        const PARALELISMO: usize = 6;
        if !self.drive_configured() {
            return Err(AcervoError::Configuracao);
        }
        let mut fila = VecDeque::new();
        for id in &self.0.pastas {
            let pasta: EntradaDrive = self.metadata(id, FILE_FIELDS).await?;
            if pasta.mime_type != FOLDER || pasta.id != *id || pasta.trashed {
                return Err(AcervoError::Drive);
            }
            fila.push_back(PastaScan {
                id: pasta.id,
                caminho: pasta.name,
                drive_id: pasta.drive_id,
            });
        }

        let mut ocorrencias = HashSet::new();
        let mut arquivos_vistos = HashSet::new();
        let mut arquivos = Vec::new();
        let mut tarefas = tokio::task::JoinSet::new();
        let mut progresso = ProgressoScan::default();

        loop {
            while tarefas.len() < PARALELISMO {
                let Some(pasta) = fila.pop_front() else {
                    break;
                };
                if !valid_id(&pasta.id) {
                    return Err(AcervoError::Drive);
                }
                if !ocorrencias.insert(pasta.id.clone()) {
                    continue;
                }
                let acervo = self.clone();
                tarefas.spawn(async move {
                    let resultado = acervo.listar_pasta(&pasta).await;
                    (pasta, resultado)
                });
            }
            let Some(resultado) = tarefas.join_next().await else {
                break;
            };
            let (pasta, resultado) = resultado.map_err(|_| AcervoError::Drive)?;
            let itens = match resultado {
                Ok(itens) => itens,
                Err(AcervoError::Permissao | AcervoError::Inexistente)
                    if !self.0.pastas.contains(&pasta.id) =>
                {
                    progresso.ignoradas += 1;
                    notificar(progresso);
                    continue;
                }
                Err(erro) => return Err(erro),
            };
            progresso.pastas += 1;
            for item in itens {
                if item.mime_type == FOLDER {
                    fila.push_back(PastaScan {
                        id: item.id,
                        caminho: format!("{} / {}", pasta.caminho, item.name),
                        drive_id: item.drive_id.or_else(|| pasta.drive_id.clone()),
                    });
                    continue;
                }
                if !arquivos_vistos.insert(item.id.clone()) {
                    continue;
                }
                let url = link_original(&item.id, item.web_view_link.as_deref());
                arquivos.push(ItemDrive {
                    id: item.id,
                    formato: formato(&item.name, &item.mime_type),
                    nome: item.name,
                    pasta: pasta.caminho.clone(),
                    tamanho: item.size.and_then(|size| size.parse().ok()),
                    versao: item.version.or(item.modified_time).unwrap_or_default(),
                    chave_conteudo: item
                        .sha256_checksum
                        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(|s| format!("sha256:{}", s.to_ascii_lowercase()))
                        .or_else(|| {
                            item.head_revision_id
                                .filter(|s| !s.is_empty())
                                .map(|s| format!("revision:{s}"))
                        }),
                    url,
                });
            }
            progresso.arquivos = arquivos.len();
            notificar(progresso);
        }
        Ok(arquivos)
    }

    async fn listar_pasta(&self, pasta: &PastaScan) -> Result<Vec<EntradaDrive>, AcervoError> {
        let query = format!("'{}' in parents and trashed = false", pasta.id);
        let fields = format!("nextPageToken,incompleteSearch,files({FILE_FIELDS})");
        let mut corpus = if self.drive_publico() {
            None
        } else {
            pasta.drive_id.as_deref()
        };
        let mut page = None;
        let mut seen_pages = HashSet::new();
        let mut items = Vec::new();
        loop {
            let mut request = self.0.cliente.get(FILES).query(&[
                ("q", query.as_str()),
                ("fields", fields.as_str()),
                ("pageSize", "1000"),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ]);
            if let Some(drive) = corpus {
                request = request.query(&[("corpora", "drive"), ("driveId", drive)]);
            }
            if let Some(token) = &page {
                request = request.query(&[("pageToken", token)]);
            }
            let response = match self.get(request).await {
                Err(AcervoError::Permissao) if page.is_none() && corpus.is_some() => {
                    corpus = None;
                    continue;
                }
                result => result?,
            };
            let batch: ListaDrive = read_json(response).await?;
            if batch.incomplete_search {
                return Err(AcervoError::Drive);
            }
            for item in batch.files.into_iter().filter(|item| !item.trashed) {
                if !valid_id(&item.id) {
                    return Err(AcervoError::Drive);
                }
                items.push(item);
            }
            let Some(token) = batch.next_page_token.filter(|token| !token.is_empty()) else {
                return Ok(items);
            };
            if !seen_pages.insert(token.clone()) {
                return Err(AcervoError::Drive);
            }
            page = Some(token);
        }
    }

    pub async fn pdf(&self, orig: &Origem, range: Option<&str>) -> Result<Response, AcervoError> {
        let range = range.map(parse_range).transpose()?;
        #[cfg(test)]
        if let Origem::Local(path) = orig {
            let mut file = tokio::fs::File::open(path).await.map_err(local_error)?;
            let total = file.metadata().await.map_err(local_error)?.len();
            let (start, end, partial) = match range {
                Some(range) => match range.resolve(total) {
                    Some((start, end)) => (start, end, true),
                    None => return Ok(unsatisfied_range(Some(total), None)),
                },
                None => (0, total.saturating_sub(1), false),
            };
            let length = if partial { end - start + 1 } else { total };
            if start != 0 {
                file.seek(SeekFrom::Start(start))
                    .await
                    .map_err(local_error)?;
            }
            let mut response = media_response(
                if partial {
                    StatusCode::PARTIAL_CONTENT
                } else {
                    StatusCode::OK
                },
                "application/pdf",
                Body::from_stream(ReaderStream::new(file.take(length))),
            );
            response
                .headers_mut()
                .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            response
                .headers_mut()
                .insert(header::CONTENT_LENGTH, length.into());
            if partial {
                response.headers_mut().insert(
                    header::CONTENT_RANGE,
                    numeric_header(format!("bytes {start}-{end}/{total}")),
                );
            }
            return Ok(response);
        }

        let id = orig.drive_id().ok_or(AcervoError::Inexistente)?;
        let range = range.map(|range| range.value());
        let upstream = self.conteudo_drive(id, range.as_deref(), None).await?;
        let status = upstream.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(unsatisfied_range(
                None,
                upstream.headers().get(header::CONTENT_RANGE).cloned(),
            ));
        }
        if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT)
            || !response_is_media(&upstream)
        {
            return Err(AcervoError::Drive);
        }
        let mut headers = upstream.headers().clone();
        let mut response = media_response(
            status,
            "application/pdf",
            Body::from_stream(upstream.bytes_stream()),
        );
        for key in [
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::ETAG,
        ] {
            if let Some(value) = headers.remove(&key) {
                response.headers_mut().insert(key, value);
            }
        }
        Ok(response)
    }

    pub async fn versao_atual(&self, orig: &Origem) -> Result<Option<String>, AcervoError> {
        let Some(id) = orig.drive_id() else {
            return Ok(None);
        };
        Ok(Some(self.revisao_drive(id).await?.versao))
    }

    async fn revisao_drive(&self, id: &str) -> Result<Revisao, AcervoError> {
        let consultada = Instant::now();
        {
            let mut revisoes = self.0.revisoes.lock().await;
            revisoes.retain(|revisao| {
                consultada.saturating_duration_since(revisao.consultada) < REVISION_TTL
            });
            if let Some(revisao) = revisoes.iter().find(|revisao| revisao.id == id) {
                return Ok(revisao.clone());
            }
        }
        let revisao = self.consultar_revisao(id).await?;
        let mut revisoes = self.0.revisoes.lock().await;
        if let Some(revisao) = revisoes
            .iter()
            .find(|revisao| revisao.id == id && revisao.consultada > consultada)
        {
            return Ok(revisao.clone());
        }
        revisoes.retain(|revisao| revisao.id != id);
        revisoes.push_front(revisao.clone());
        revisoes.truncate(REVISION_LIMIT);
        Ok(revisao)
    }

    async fn consultar_revisao(&self, id: &str) -> Result<Revisao, AcervoError> {
        let consultada = Instant::now();
        let atual: VersaoDrive = self.metadata(id, REVISION_FIELDS).await?;
        if atual.trashed {
            return Err(AcervoError::Inexistente);
        }
        let pode_baixar = atual
            .capabilities
            .and_then(|permissoes| permissoes.can_download);
        match pode_baixar {
            Some(true) => {}
            Some(false) => return Err(AcervoError::Permissao),
            None if self.drive_publico() => {
                // Public metadata may lack user-specific capabilities. Check access
                // using the official media endpoint and discard the body.
                let request = self.media(id)?.header(header::RANGE, "bytes=0-0");
                let probe = self.get(request).await?;
                if !matches!(probe.status(), StatusCode::OK | StatusCode::PARTIAL_CONTENT)
                    || !response_is_media(&probe)
                {
                    return Err(AcervoError::Permissao);
                }
            }
            None => return Err(AcervoError::Permissao),
        }
        let download = (self.drive_publico() && pode_baixar == Some(true))
            .then_some(atual.web_content_link)
            .flatten()
            .and_then(|link| Url::parse(&link).ok())
            .filter(|url| drive_public_download(url, id));
        Ok(Revisao {
            id: id.to_owned(),
            versao: atual.version,
            consultada,
            download,
        })
    }

    pub async fn paginas_com_modo(
        &self,
        orig: &Origem,
        formato: &str,
    ) -> Result<(usize, &'static str), AcervoError> {
        let (contents, mode) = self.archive(orig, formato, None).await?;
        match contents {
            Conteudo::Total(n) => Ok((n, mode)),
            Conteudo::Imagem(..) => Err(AcervoError::Arquivo),
        }
    }

    pub async fn pagina(
        &self,
        orig: &Origem,
        formato: &str,
        numero: usize,
    ) -> Result<Response, AcervoError> {
        if numero == 0 {
            return Err(AcervoError::Inexistente);
        }
        let (contents, mode) = self.archive(orig, formato, Some(numero)).await?;
        let Conteudo::Imagem(mime, bytes) = contents else {
            return Err(AcervoError::Arquivo);
        };
        let mut response = media_response(StatusCode::OK, mime, Body::from(bytes));
        response
            .headers_mut()
            .insert("x-estante-modo-leitura", HeaderValue::from_static(mode));
        Ok(response)
    }

    async fn archive(
        &self,
        orig: &Origem,
        formato: &str,
        page: Option<usize>,
    ) -> Result<(Conteudo, &'static str), AcervoError> {
        if !matches!(formato, "cbz" | "cbr") {
            return Err(AcervoError::Formato);
        }
        let _slot = tokio::time::timeout(Duration::from_secs(12), self.0.arquivo_slots.acquire())
            .await
            .map_err(|_| AcervoError::Ocupado)?
            .map_err(|_| AcervoError::Ocupado)?;
        #[cfg(test)]
        if let Origem::Local(path) = orig {
            return Ok((read_archive_file(path, formato, page).await?, "local"));
        }

        let id = orig.drive_id().ok_or(AcervoError::Inexistente)?;
        if formato == "cbz" {
            match self.zip_ranges(id, page).await {
                Ok(contents) => return Ok((contents, "intervalos")),
                Err(AcervoError::SemIntervalos) => {}
                Err(error) => return Err(error),
            }
        }
        let temp = self.stage(id, orig.session()).await?;
        let contents = read_archive_file(temp.arquivo.path(), formato, page).await?;
        Ok((contents, "temporario"))
    }

    async fn zip_ranges(&self, id: &str, page: Option<usize>) -> Result<Conteudo, AcervoError> {
        let first = self.range_block(id, 0, BLOCK_SIZE - 1, None).await?;
        let acervo = self.clone();
        let id = id.to_owned();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let problema = Rc::new(Cell::new(None));
            let range_reader = LeitorDrive {
                acervo,
                id,
                runtime,
                total: first.total,
                etag: first.etag,
                posicao: 0,
                baixado: first.bytes.len() as u64,
                blocos: VecDeque::from([(0, first.bytes)]),
                problema: problema.clone(),
                deadline: Instant::now() + Duration::from_secs(60),
            };
            read_zip(range_reader, page).map_err(|default| problema.get().unwrap_or(default))
        })
        .await
        .map_err(|_| AcervoError::Arquivo)?
    }

    async fn range_block(
        &self,
        id: &str,
        start: u64,
        end: u64,
        etag: Option<&HeaderValue>,
    ) -> Result<BlocoDrive, AcervoError> {
        let range = format!("bytes={start}-{end}");
        let etag = etag.filter(|etag| !etag.as_bytes().starts_with(b"W/"));
        let response = self.conteudo_drive(id, Some(&range), etag).await?;
        let status = response.status();
        if !response_is_media(&response) {
            return Err(AcervoError::Drive);
        }
        if status == StatusCode::OK && start == 0 && etag.is_none() {
            return Err(AcervoError::SemIntervalos);
        }
        if status == StatusCode::RANGE_NOT_SATISFIABLE && start == 0 {
            return Err(AcervoError::Arquivo);
        }
        if status != StatusCode::PARTIAL_CONTENT {
            return Err(AcervoError::Drive);
        }
        let (actual_start, actual_end, total) = response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_content_range)
            .ok_or(AcervoError::Drive)?;
        if actual_start != start || actual_end != end.min(total - 1) {
            return Err(AcervoError::Drive);
        }
        let actual_etag = response.headers().get(header::ETAG).cloned();
        if etag
            .zip(actual_etag.as_ref())
            .is_some_and(|(old, new)| old != new)
        {
            return Err(AcervoError::Drive);
        }
        let length = (actual_end - actual_start + 1) as usize;
        let bytes = read_bounded(response, length).await?;
        if bytes.len() != length {
            return Err(AcervoError::Drive);
        }
        Ok(BlocoDrive {
            bytes,
            total,
            etag: actual_etag,
        })
    }

    async fn stage(
        &self,
        id: &str,
        sessao: Option<&str>,
    ) -> Result<Arc<ArquivoTemporario>, AcervoError> {
        let mut cache = self.0.stage.lock().await;
        let version = self.consultar_revisao(id).await?.versao;
        if let Some(entry) = cache.as_mut().filter(|entry| {
            sessao == Some(entry.sessao.as_str())
                && entry.id == id
                && entry.versao == version
                && entry.usado.elapsed() < STAGE_IDLE
                && entry.arquivo.criado.elapsed() < STAGE_LIFETIME
        }) {
            entry.usado = Instant::now();
            return Ok(entry.arquivo.clone());
        }
        *cache = None;
        let slot = tokio::time::timeout(
            Duration::from_secs(35),
            self.0.stage_slot.clone().acquire_owned(),
        )
        .await
        .map_err(|_| AcervoError::Ocupado)?
        .map_err(|_| AcervoError::Ocupado)?;
        self.0.preparando.fetch_add(1, AtomicOrdering::Relaxed);
        let _guard = Preparacao(&self.0.preparando);
        let file = tokio::time::timeout(Duration::from_secs(180), self.baixar_temporario(id))
            .await
            .map_err(|_| AcervoError::Drive)??;
        if self.consultar_revisao(id).await?.versao != version {
            return Err(AcervoError::Drive);
        }
        let arquivo = Arc::new(ArquivoTemporario {
            arquivo: file,
            criado: Instant::now(),
            _vaga: slot,
        });
        if let Some(sessao) = sessao {
            *cache = Some(CacheTemporario {
                sessao: sessao.to_owned(),
                id: id.to_owned(),
                versao: version,
                usado: Instant::now(),
                arquivo: arquivo.clone(),
            });
            monitorar_temporario(&self.0, &arquivo);
        }
        Ok(arquivo)
    }

    async fn baixar_temporario(&self, id: &str) -> Result<NamedTempFile, AcervoError> {
        let mut upstream = self.conteudo_drive(id, None, None).await?;
        if upstream.status() != StatusCode::OK || !response_is_media(&upstream) {
            return Err(AcervoError::Drive);
        }
        if upstream
            .content_length()
            .is_some_and(|length| length > MAX_STAGE)
        {
            return Err(AcervoError::Grande);
        }
        let pasta = pasta_dados().join("preparacao");
        tokio::fs::create_dir_all(&pasta)
            .await
            .map_err(local_error)?;
        let temp = tempfile::Builder::new()
            .prefix("estantehq-")
            .tempfile_in(pasta)
            .map_err(local_error)?;
        let mut output = tokio::fs::File::from_std(temp.reopen().map_err(local_error)?);
        let mut written = 0;
        while let Some(chunk) = upstream.chunk().await.map_err(|_| AcervoError::Drive)? {
            written += chunk.len() as u64;
            if written > MAX_STAGE {
                return Err(AcervoError::Grande);
            }
            output.write_all(&chunk).await.map_err(local_error)?;
        }
        output.flush().await.map_err(local_error)?;
        Ok(temp)
    }

    async fn conteudo_drive(
        &self,
        id: &str,
        range: Option<&str>,
        if_range: Option<&HeaderValue>,
    ) -> Result<reqwest::Response, AcervoError> {
        if self.drive_publico()
            && let Some(url) = self.revisao_drive(id).await?.download
            && let Some(response) = self.baixar_pelo_link(url, range, if_range).await?
        {
            return Ok(response);
        }
        self.get(intervalo_drive(self.media(id)?, range, if_range))
            .await
    }

    async fn baixar_pelo_link(
        &self,
        mut url: Url,
        range: Option<&str>,
        if_range: Option<&HeaderValue>,
    ) -> Result<Option<reqwest::Response>, AcervoError> {
        for _ in 0..5 {
            let request = self
                .0
                .cliente
                .get(url)
                .header(header::ACCEPT_ENCODING, "identity");
            let Ok(response) = intervalo_drive(request, range, if_range).send().await else {
                return Ok(None);
            };
            match response.status() {
                StatusCode::OK | StatusCode::PARTIAL_CONTENT if response_is_media(&response) => {
                    return Ok(Some(response));
                }
                StatusCode::RANGE_NOT_SATISFIABLE => return Ok(Some(response)),
                StatusCode::TOO_MANY_REQUESTS => return Err(AcervoError::TrafegoLimitado),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    return Err(AcervoError::Permissao);
                }
                status if status.is_redirection() => {
                    let Some(next) = response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|location| location.to_str().ok())
                        .and_then(|location| response.url().join(location).ok())
                        .filter(drive_public_destination)
                    else {
                        return Ok(None);
                    };
                    url = next;
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    fn media(&self, id: &str) -> Result<RequestBuilder, AcervoError> {
        Ok(self
            .arquivo_request(id)?
            .query(&[("alt", "media")])
            .header(header::ACCEPT_ENCODING, "identity"))
    }

    fn arquivo_request(&self, id: &str) -> Result<RequestBuilder, AcervoError> {
        if !valid_id(id) {
            return Err(AcervoError::Inexistente);
        }
        Ok(self
            .0
            .cliente
            .get(format!("{FILES}/{id}"))
            .query(&[("supportsAllDrives", "true")]))
    }

    async fn metadata<T: serde::de::DeserializeOwned>(
        &self,
        id: &str,
        fields: &str,
    ) -> Result<T, AcervoError> {
        read_json(
            self.get(self.arquivo_request(id)?.query(&[("fields", fields)]))
                .await?,
        )
        .await
    }

    async fn get(&self, request: RequestBuilder) -> Result<reqwest::Response, AcervoError> {
        for attempt in 0..4 {
            let mut call = request.try_clone().ok_or(AcervoError::Drive)?;
            let token = if let Some(Autorizar::ChavePublica(key)) = self.0.auth.as_ref() {
                call = call.header(API_KEY_HEADER, key);
                None
            } else {
                let token = self.token().await?;
                call = call.bearer_auth(&token);
                Some(token)
            };
            let call = call.build().map_err(|_| AcervoError::Drive)?;
            let response = self.send_drive(call).await;
            let response = match response {
                Ok(response) => response,
                Err(_) if attempt < 3 => {
                    backoff(attempt, None).await;
                    continue;
                }
                Err(_) => return Err(AcervoError::Drive),
            };
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED {
                if let Some(token) = token
                    && attempt == 0
                    && self.invalidate(&token).await
                {
                    continue;
                }
                return Err(AcervoError::Configuracao);
            }
            if status == StatusCode::NOT_FOUND {
                return Err(AcervoError::Inexistente);
            }
            let retry = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok());
            let retryable = if matches!(status, StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST) {
                let bytes = read_bounded(response, 64 * 1024).await.unwrap_or_default();
                if is_drive_configuration_error(&bytes) {
                    return Err(AcervoError::Configuracao);
                }
                if status == StatusCode::FORBIDDEN
                    && String::from_utf8_lossy(&bytes).contains("may be sending automated queries")
                {
                    return Err(AcervoError::TrafegoLimitado);
                }
                if !is_drive_rate_limit(&bytes) {
                    return Err(if status == StatusCode::FORBIDDEN {
                        AcervoError::Permissao
                    } else {
                        AcervoError::Drive
                    });
                }
                true
            } else if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                true
            } else if status.is_success()
                || status.is_redirection()
                || status == StatusCode::RANGE_NOT_SATISFIABLE
            {
                return Ok(response);
            } else {
                return Err(AcervoError::Drive);
            };
            if retryable && attempt < 3 {
                backoff(attempt, retry).await;
                continue;
            }
            return Err(AcervoError::Ocupado);
        }
        Err(AcervoError::Drive)
    }

    async fn send_drive(
        &self,
        mut call: reqwest::Request,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let media = drive_media_request(call.url());
        for _ in 0..3 {
            let Some(mut next_call) = call.try_clone() else {
                return self.0.cliente.execute(call).await;
            };
            let response = self.0.cliente.execute(call).await?;
            if !media || !response.status().is_redirection() {
                return Ok(response);
            }
            let Some(next_url) = response
                .headers()
                .get(header::LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| response.url().join(location).ok())
                .filter(drive_media_destination)
            else {
                return Ok(response);
            };
            if next_url.origin() != response.url().origin() {
                next_call.headers_mut().remove(header::AUTHORIZATION);
                next_call.headers_mut().remove(API_KEY_HEADER);
            }
            *next_call.url_mut() = next_url;
            call = next_call;
        }
        self.0.cliente.execute(call).await
    }

    async fn token(&self) -> Result<String, AcervoError> {
        let Some(auth) = &self.0.auth else {
            return Err(AcervoError::Configuracao);
        };
        let (oauth, token) = match auth {
            Autorizar::ChavePublica(_) => return Err(AcervoError::Configuracao),
            Autorizar::AccessToken(token) => return Ok(token.clone()),
            Autorizar::Refresh { oauth, token } => (oauth, token),
        };
        let mut current = token.lock().await;
        if let Some(token) = current
            .as_ref()
            .filter(|token| token.valido_ate > Instant::now())
        {
            return Ok(token.valor.clone());
        }

        let response = self
            .0
            .cliente
            .post(TOKEN_URL)
            .form(&[
                ("client_id", oauth.client_id.as_str()),
                ("client_secret", oauth.client_secret.as_str()),
                ("refresh_token", oauth.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|_| AcervoError::Drive)?;
        if !response.status().is_success() {
            return Err(if response.status().is_server_error() {
                AcervoError::Drive
            } else {
                AcervoError::Configuracao
            });
        }
        let new: TokenResponse = read_json(response).await?;
        if new.access_token.is_empty() || new.expires_in == 0 {
            return Err(AcervoError::Configuracao);
        }
        let validade = new.expires_in.min(86_400).saturating_sub(60).max(1);
        *current = Some(TokenCache {
            valor: new.access_token.clone(),
            valido_ate: Instant::now() + Duration::from_secs(validade),
        });
        Ok(new.access_token)
    }

    async fn invalidate(&self, rejected: &str) -> bool {
        if let Some(Autorizar::Refresh { token, .. }) = &self.0.auth {
            let mut token = token.lock().await;
            if token.as_ref().is_some_and(|token| token.valor == rejected) {
                *token = None;
            }
            return true;
        }
        false
    }
}

fn monitorar_temporario(estado: &Arc<Estado>, arquivo: &Arc<ArquivoTemporario>) {
    let estado = Arc::downgrade(estado);
    let arquivo = Arc::downgrade(arquivo);
    tokio::spawn(async move {
        let mut delay = STAGE_IDLE;
        loop {
            tokio::time::sleep(delay).await;
            let Some(estado) = estado.upgrade() else {
                break;
            };
            let mut cache = estado.stage.lock().await;
            let Some(entry) = cache
                .as_ref()
                .filter(|entry| arquivo.ptr_eq(&Arc::downgrade(&entry.arquivo)))
            else {
                break;
            };
            delay = STAGE_IDLE
                .saturating_sub(entry.usado.elapsed())
                .min(STAGE_LIFETIME.saturating_sub(entry.arquivo.criado.elapsed()));
            if delay.is_zero() {
                *cache = None;
                break;
            }
        }
    });
}

fn pasta_dados() -> PathBuf {
    env::var_os("ESTANTEHQ_DADOS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dados"))
}

fn carregar_credenciais() -> Result<Option<Autorizar>, AcervoError> {
    let oauth_explicito = [
        "ESTANTEHQ_DRIVE_ACCESS_TOKEN",
        "ESTANTEHQ_DRIVE_CLIENT_ID",
        "ESTANTEHQ_DRIVE_CLIENT_SECRET",
        "ESTANTEHQ_DRIVE_REFRESH_TOKEN",
        "ESTANTEHQ_DRIVE_OAUTH_FILE",
    ]
    .into_iter()
    .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()));
    if oauth_explicito {
        return carregar_oauth();
    }
    let key = match env_value("ESTANTEHQ_DRIVE_API_KEY") {
        Some(value) => Some(value),
        None => {
            let explicit = env::var_os("ESTANTEHQ_DRIVE_API_KEY_FILE").map(PathBuf::from);
            let path = explicit
                .clone()
                .unwrap_or_else(|| pasta_dados().join("credenciais/drive-api-key.txt"));
            read_credential(&path, explicit.is_some(), 4096)?
                .map(String::from_utf8)
                .transpose()
                .map_err(|_| AcervoError::Configuracao)?
        }
    };
    if let Some(key) = key {
        return Ok(Some(Autorizar::ChavePublica(api_key_header(&key)?)));
    }
    carregar_oauth()
}

fn api_key_header(raw: &str) -> Result<HeaderValue, AcervoError> {
    let key = raw.trim_start_matches('\u{feff}').trim();
    if key.is_empty()
        || key.len() > 512
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(AcervoError::Configuracao);
    }
    let mut header = HeaderValue::from_str(key).map_err(|_| AcervoError::Configuracao)?;
    header.set_sensitive(true);
    Ok(header)
}

fn read_credential(
    path: &Path,
    required: bool,
    limit: u64,
) -> Result<Option<Vec<u8>>, AcervoError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if !required && error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(AcervoError::Configuracao),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AcervoError::Configuracao)?;
    if bytes.len() as u64 > limit {
        return Err(AcervoError::Configuracao);
    }
    Ok(Some(bytes))
}

fn carregar_oauth() -> Result<Option<Autorizar>, AcervoError> {
    if let Some(token) = env_value("ESTANTEHQ_DRIVE_ACCESS_TOKEN") {
        return Ok(Some(Autorizar::AccessToken(token)));
    }
    let env_oauth = (
        env_value("ESTANTEHQ_DRIVE_CLIENT_ID"),
        env_value("ESTANTEHQ_DRIVE_CLIENT_SECRET"),
        env_value("ESTANTEHQ_DRIVE_REFRESH_TOKEN"),
    );
    let oauth = match env_oauth {
        (Some(client_id), Some(client_secret), Some(refresh_token)) => OAuth {
            client_id,
            client_secret,
            refresh_token,
        },
        (None, None, None) => {
            let explicit = env::var_os("ESTANTEHQ_DRIVE_OAUTH_FILE").map(PathBuf::from);
            let path = explicit
                .clone()
                .unwrap_or_else(|| pasta_dados().join("credenciais/drive-oauth.json"));
            let Some(bytes) = read_credential(&path, explicit.is_some(), 64 * 1024)? else {
                return Ok(None);
            };
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .map_err(|_| AcervoError::Configuracao)?
        }
        _ => return Err(AcervoError::Configuracao),
    };
    if [&oauth.client_id, &oauth.client_secret, &oauth.refresh_token]
        .into_iter()
        .any(|field| field.trim().is_empty())
    {
        return Err(AcervoError::Configuracao);
    }
    Ok(Some(Autorizar::Refresh {
        oauth,
        token: Mutex::new(None),
    }))
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn ler_pastas(valor: &str) -> Result<Vec<String>, AcervoError> {
    let mut vistas = HashSet::new();
    valor
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.starts_with('#') && vistas.insert(*id))
        .map(|id| {
            if valid_id(id) {
                Ok(id.to_owned())
            } else {
                Err(AcervoError::Configuracao)
            }
        })
        .collect()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn segura(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
}

fn drive_media_request(url: &Url) -> bool {
    segura(url)
        && url.host_str() == Some("www.googleapis.com")
        && url
            .path()
            .strip_prefix("/drive/v3/files/")
            .is_some_and(valid_id)
        && url
            .query_pairs()
            .any(|(key, value)| key == "alt" && value == "media")
}

fn drive_media_destination(url: &Url) -> bool {
    if !segura(url) {
        return false;
    }
    match url.host_str() {
        Some("www.googleapis.com" | "content.googleapis.com") => url
            .path()
            .strip_prefix("/drive/v3/files/")
            .is_some_and(valid_id),
        Some("drive.google.com") => matches!(url.path(), "/uc" | "/download"),
        Some("drive.usercontent.google.com") => url.path() == "/download",
        _ => false,
    }
}

fn drive_public_destination(url: &Url) -> bool {
    drive_media_destination(url)
        && url.fragment().is_none()
        && !url
            .query_pairs()
            .any(|(key, _)| key.eq_ignore_ascii_case("acknowledgeAbuse"))
}

fn drive_public_download(url: &Url, id: &str) -> bool {
    drive_public_destination(url)
        && matches!(
            url.host_str(),
            Some("drive.google.com" | "drive.usercontent.google.com")
        )
        && url
            .query_pairs()
            .filter(|(key, _)| key == "id")
            .map(|(_, value)| value)
            .eq([id])
}

fn intervalo_drive(
    mut request: RequestBuilder,
    range: Option<&str>,
    if_range: Option<&HeaderValue>,
) -> RequestBuilder {
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    if let Some(if_range) = if_range {
        request = request.header(header::IF_RANGE, if_range);
    }
    request
}

fn response_is_media(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_none_or(|mime| {
            !matches!(
                mime.trim(),
                "text/html" | "application/json" | "application/xhtml+xml"
            )
        })
}

fn link_original(id: &str, url: Option<&str>) -> String {
    if let Some(url) = url.and_then(|url| Url::parse(url).ok()).filter(|url| {
        segura(url) && matches!(url.host_str(), Some("drive.google.com" | "docs.google.com"))
    }) {
        return url.into();
    }
    format!("https://drive.google.com/open?id={id}")
}

fn formato(name: &str, mime: &str) -> String {
    if mime == SHORTCUT {
        return "atalho".to_owned();
    }
    if mime == "application/pdf" {
        return "pdf".to_owned();
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    if let Some(ext) = ext {
        return ext.to_ascii_lowercase();
    }
    match mime {
        "application/vnd.comicbook+zip" => "cbz",
        "application/vnd.comicbook-rar" => "cbr",
        _ => "outro",
    }
    .to_owned()
}

async fn read_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, AcervoError> {
    if !response.status().is_success() {
        return Err(AcervoError::Drive);
    }
    let bytes = read_bounded(response, MAX_METADATA).await?;
    serde_json::from_slice(&bytes).map_err(|_| AcervoError::Drive)
}

async fn read_bounded(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, AcervoError> {
    if response
        .content_length()
        .is_some_and(|length| length > max as u64)
    {
        return Err(AcervoError::Grande);
    }
    let mut result = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| AcervoError::Drive)? {
        if chunk.len() > max - result.len() {
            return Err(AcervoError::Grande);
        }
        result.extend_from_slice(&chunk);
    }
    Ok(result)
}

fn is_drive_rate_limit(data: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(data) else {
        return false;
    };
    value
        .pointer("/error/errors")
        .and_then(|errors| errors.as_array())
        .is_some_and(|errors| {
            errors.iter().any(|error| {
                matches!(
                    error.get("reason").and_then(|reason| reason.as_str()),
                    Some("rateLimitExceeded" | "userRateLimitExceeded" | "downloadQuotaExceeded")
                )
            })
        })
}

fn is_drive_configuration_error(data: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(data) else {
        return false;
    };
    ["/error/errors", "/error/details"].into_iter().any(|path| {
        value
            .pointer(path)
            .and_then(|details| details.as_array())
            .is_some_and(|details| {
                details.iter().any(|detail| {
                    matches!(
                        detail.get("reason").and_then(|reason| reason.as_str()),
                        Some(
                            "accessNotConfigured"
                                | "keyInvalid"
                                | "SERVICE_DISABLED"
                                | "API_KEY_INVALID"
                                | "API_KEY_SERVICE_BLOCKED"
                                | "API_KEY_HTTP_REFERRER_BLOCKED"
                                | "API_KEY_IP_ADDRESS_BLOCKED"
                        )
                    )
                })
            })
    })
}

async fn backoff(attempt: u32, retry_after: Option<u64>) {
    let random_delay = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as u64
        % 175;
    let delay = retry_after
        .map(|seconds| seconds.clamp(1, 10) * 1000)
        .unwrap_or(250 * (1 << attempt));
    tokio::time::sleep(Duration::from_millis(delay + random_delay)).await;
}

fn media_response(status: StatusCode, mime: &'static str, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    private_headers(response.headers_mut());
    response
}

fn private_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

fn numeric_header(value: String) -> HeaderValue {
    // Only called with values formatted from integers and HTTP range syntax.
    HeaderValue::from_str(&value).expect("numeric HTTP header")
}

fn unsatisfied_range(total: Option<u64>, upstream: Option<HeaderValue>) -> Response {
    let mut response = AcervoError::Intervalo.into_response();
    if let Some(value) =
        upstream.or_else(|| total.map(|total| numeric_header(format!("bytes */{total}"))))
    {
        response.headers_mut().insert(header::CONTENT_RANGE, value);
    }
    response
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ByteRange {
    Fim(u64),
    Inicio(u64, Option<u64>),
}

impl ByteRange {
    #[cfg(test)]
    fn resolve(self, length: u64) -> Option<(u64, u64)> {
        let last = length.checked_sub(1)?;
        match self {
            Self::Fim(count) if count > 0 => Some((length.saturating_sub(count), last)),
            Self::Inicio(start, end) if start <= last => {
                Some((start, end.unwrap_or(last).min(last)))
            }
            _ => None,
        }
    }

    fn value(self) -> String {
        match self {
            Self::Fim(count) => format!("bytes=-{count}"),
            Self::Inicio(start, None) => format!("bytes={start}-"),
            Self::Inicio(start, Some(end)) => format!("bytes={start}-{end}"),
        }
    }
}

fn number(input: &str) -> Option<u64> {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse().ok()
}

fn parse_range(value: &str) -> Result<ByteRange, AcervoError> {
    let (head, tail) = value
        .trim()
        .strip_prefix("bytes=")
        .and_then(|v| v.split_once('-'))
        .ok_or(AcervoError::Intervalo)?;
    if head.is_empty() {
        return number(tail)
            .filter(|count| *count > 0)
            .map(ByteRange::Fim)
            .ok_or(AcervoError::Intervalo);
    }
    let start = number(head).ok_or(AcervoError::Intervalo)?;
    if tail.is_empty() {
        return Ok(ByteRange::Inicio(start, None));
    }
    let end = number(tail)
        .filter(|end| *end >= start)
        .ok_or(AcervoError::Intervalo)?;
    Ok(ByteRange::Inicio(start, Some(end)))
}

fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, total) = (number(start)?, number(end)?, number(total)?);
    (start <= end && end < total).then_some((start, end, total))
}

fn local_error(error: io::Error) -> AcervoError {
    match error.kind() {
        io::ErrorKind::NotFound => AcervoError::Inexistente,
        io::ErrorKind::PermissionDenied => AcervoError::Permissao,
        _ => AcervoError::Arquivo,
    }
}

struct BlocoDrive {
    bytes: Vec<u8>,
    total: u64,
    etag: Option<HeaderValue>,
}

struct LeitorDrive {
    acervo: Acervo,
    id: String,
    runtime: tokio::runtime::Handle,
    total: u64,
    etag: Option<HeaderValue>,
    posicao: u64,
    baixado: u64,
    blocos: VecDeque<(u64, Vec<u8>)>,
    problema: Rc<Cell<Option<AcervoError>>>,
    deadline: Instant,
}

impl Read for LeitorDrive {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if target.is_empty() || self.posicao >= self.total {
            return Ok(0);
        }
        let start = self.posicao / BLOCK_SIZE * BLOCK_SIZE;
        let end = start.saturating_add(BLOCK_SIZE - 1).min(self.total - 1);
        let block = if let Some(index) = self.blocos.iter().position(|(key, _)| *key == start) {
            self.blocos.remove(index).expect("available range block").1
        } else {
            let length = end - start + 1;
            if length > MAX_RANGE_BYTES - self.baixado {
                self.problema.set(Some(AcervoError::Grande));
                return Err(io::Error::other("archive range budget"));
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let result = self.runtime.block_on(async {
                tokio::time::timeout(
                    remaining,
                    self.acervo
                        .range_block(&self.id, start, end, self.etag.as_ref()),
                )
                .await
                .map_err(|_| AcervoError::Drive)?
            });
            match result {
                Ok(block) if block.total == self.total => {
                    self.baixado += length;
                    block.bytes
                }
                Ok(_) => {
                    self.problema.set(Some(AcervoError::Drive));
                    return Err(io::Error::other("archive changed"));
                }
                Err(error) => {
                    self.problema.set(Some(error));
                    return Err(io::Error::other("archive range unavailable"));
                }
            }
        };
        let index = (self.posicao - start) as usize;
        let count = (block.len() - index).min(target.len());
        target[..count].copy_from_slice(&block[index..index + count]);
        self.posicao += count as u64;
        self.blocos.push_front((start, block));
        self.blocos.truncate(4);
        Ok(count)
    }
}

impl Seek for LeitorDrive {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.posicao = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(offset) => self.posicao.checked_add_signed(offset),
            SeekFrom::End(offset) => self.total.checked_add_signed(offset),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "archive position"))?;
        Ok(self.posicao)
    }
}

enum Conteudo {
    Total(usize),
    Imagem(&'static str, Vec<u8>),
}

async fn read_archive_file(
    path: &Path,
    formato: &str,
    page: Option<usize>,
) -> Result<Conteudo, AcervoError> {
    if formato == "cbr" {
        return read_rar(path, page).await;
    }
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || read_zip(fs::File::open(path).map_err(local_error)?, page))
        .await
        .map_err(|_| AcervoError::Arquivo)?
}

fn read_zip(mut reader: impl Read + Seek, page: Option<usize>) -> Result<Conteudo, AcervoError> {
    validate_zip_directory(&mut reader)?;
    let mut zip = ZipArchive::new(reader).map_err(|_| AcervoError::Arquivo)?;
    let mut pages: Vec<_> = zip
        .file_names()
        .filter_map(|name| image_path(name).map(|mime| (name.to_owned(), mime)))
        .collect();
    if pages.is_empty() {
        return Err(AcervoError::Arquivo);
    }
    let Some(page) = page else {
        return Ok(Conteudo::Total(pages.len()));
    };
    pages.sort_by(|a, b| natural_compare(&a.0, &b.0));
    let (name, expected) = pages.get(page - 1).ok_or(AcervoError::Inexistente)?;
    let mut entry = zip.by_name(name).map_err(|_| AcervoError::Arquivo)?;
    if !entry.is_file() {
        return Err(AcervoError::Inexistente);
    }
    if entry.size() > MAX_IMAGE as u64 {
        return Err(AcervoError::Grande);
    }
    let mut bytes = Vec::new();
    (&mut entry)
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AcervoError::Arquivo)?;
    make_image(expected, bytes)
}

fn validate_zip_directory(reader: &mut (impl Read + Seek)) -> Result<(), AcervoError> {
    let size = reader.seek(SeekFrom::End(0)).map_err(local_error)?;
    let tail_len = size.min(65_557);
    reader
        .seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(local_error)?;
    let mut tail = vec![0; tail_len as usize];
    reader.read_exact(&mut tail).map_err(local_error)?;
    let Some(end) = tail
        .windows(22)
        .enumerate()
        .rfind(|(index, header)| {
            header.starts_with(b"PK\x05\x06")
                && *index + 22 + u16::from_le_bytes([header[20], header[21]]) as usize == tail.len()
        })
        .map(|(_, header)| header)
    else {
        return Err(AcervoError::Arquivo);
    };
    let entries = u16::from_le_bytes([end[10], end[11]]) as usize;
    let directory_len = u32::from_le_bytes([end[12], end[13], end[14], end[15]]);
    if entries == usize::from(u16::MAX) || directory_len == u32::MAX {
        return Err(AcervoError::Grande);
    }
    if entries > MAX_ENTRIES || u64::from(directory_len) > 16 * 1024 * 1024 {
        return Err(AcervoError::Grande);
    }
    Ok(())
}

fn image_path(name: &str) -> Option<&'static str> {
    if name.is_empty()
        || name.len() > 1024
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | '*' | '?' | '[' | ']' | ':'))
        || name.split('/').any(|part| {
            part.is_empty() || part.starts_with('.') || part.eq_ignore_ascii_case("__MACOSX")
        })
    {
        return None;
    }
    let (base, ext) = name.rsplit_once('.')?;
    if base.is_empty() {
        return None;
    }
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jfif" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1A\n") {
        return Some("image/png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.get(4..8) == Some(b"ftyp") && matches!(bytes.get(8..12), Some(b"avif" | b"avis")) {
        return Some("image/avif");
    }
    None
}

fn make_image(expected: &'static str, bytes: Vec<u8>) -> Result<Conteudo, AcervoError> {
    if bytes.len() > MAX_IMAGE {
        return Err(AcervoError::Grande);
    }
    if image_type(&bytes) != Some(expected) {
        return Err(AcervoError::Arquivo);
    }
    Ok(Conteudo::Imagem(expected, bytes))
}

fn natural_compare(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let (left, right) = (a.to_lowercase(), b.to_lowercase());
    let (mut l, mut r) = (left.as_bytes(), right.as_bytes());
    while let (Some(&x), Some(&y)) = (l.first(), r.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let i = l
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(l.len());
            let j = r
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(r.len());
            let nonzero_l = l[..i].iter().position(|b| *b != b'0').unwrap_or(i);
            let nonzero_r = r[..j].iter().position(|b| *b != b'0').unwrap_or(j);
            let (nx, ny) = (&l[nonzero_l..i], &r[nonzero_r..j]);
            let order = nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny));
            if order != Equal {
                return order;
            }
            l = &l[i..];
            r = &r[j..];
        } else {
            let order = x.cmp(&y);
            if order != Equal {
                return order;
            }
            l = &l[1..];
            r = &r[1..];
        }
    }
    l.len().cmp(&r.len()).then_with(|| a.cmp(b))
}

async fn read_rar(path: &Path, page: Option<usize>) -> Result<Conteudo, AcervoError> {
    let mut file = tokio::fs::File::open(path).await.map_err(local_error)?;
    let mut magic = [0; 8];
    file.read_exact(&mut magic).await.map_err(local_error)?;
    if !magic.starts_with(b"Rar!\x1A\x07\x00") && &magic != b"Rar!\x1A\x07\x01\x00" {
        return Err(AcervoError::Arquivo);
    }
    drop(file);
    let listing = run_tar(path, None, 4 * 1024 * 1024).await?;
    let names = std::str::from_utf8(&listing).map_err(|_| AcervoError::Arquivo)?;
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    for (line, name) in names.lines().enumerate() {
        if line >= MAX_ENTRIES {
            return Err(AcervoError::Grande);
        }
        let Some(mime) = image_path(name) else {
            continue;
        };
        if seen.insert(name) {
            candidates.push((name, mime));
        } else {
            repeated.insert(name);
        }
    }
    candidates.retain(|(name, _)| !repeated.contains(name));
    if candidates.is_empty() {
        return Err(AcervoError::Arquivo);
    }
    let Some(page) = page else {
        return Ok(Conteudo::Total(candidates.len()));
    };
    candidates.sort_by(|a, b| natural_compare(a.0, b.0));
    let (name, mime) = candidates.get(page - 1).ok_or(AcervoError::Inexistente)?;
    make_image(mime, run_tar(path, Some(name), MAX_IMAGE).await?)
}

async fn run_tar(path: &Path, name: Option<&str>, limit: usize) -> Result<Vec<u8>, AcervoError> {
    let cmd = if cfg!(windows) {
        PathBuf::from(env::var_os("SystemRoot").ok_or(AcervoError::Formato)?)
            .join("System32/tar.exe")
    } else {
        PathBuf::from("bsdtar")
    };
    let mut command = tokio::process::Command::new(cmd);
    command
        .arg(if name.is_some() { "-xOf" } else { "-tf" })
        .arg(path);
    if let Some(name) = name {
        command.arg("--").arg(name);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| AcervoError::Formato)?;
    let stdout = child.stdout.take().ok_or(AcervoError::Arquivo)?;
    tokio::time::timeout(Duration::from_secs(40), async {
        let mut bytes = Vec::new();
        stdout
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(local_error)?;
        if bytes.len() > limit {
            return Err(AcervoError::Grande);
        }
        if !child.wait().await.map_err(local_error)?.success() {
            return Err(AcervoError::Formato);
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| AcervoError::Ocupado)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";
    const GIF2: &[u8] = b"GIF87a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";

    #[test]
    fn range_parser_rejects_multiple_and_overflow() {
        assert_eq!(parse_range("bytes=0-2").unwrap().resolve(10), Some((0, 2)));
        assert_eq!(parse_range("bytes=8-").unwrap().resolve(10), Some((8, 9)));
        assert_eq!(parse_range("bytes=-50").unwrap().resolve(10), Some((0, 9)));
        assert_eq!(parse_range("bytes=10-20").unwrap().resolve(10), None);
        assert_eq!(parse_range("bytes=0-").unwrap().resolve(0), None);
        assert_eq!(parse_range("bytes=1-2,4-6"), Err(AcervoError::Intervalo));
        assert_eq!(
            parse_range("bytes=18446744073709551616-"),
            Err(AcervoError::Intervalo)
        );
        assert_eq!(parse_content_range("bytes 4-7/10"), Some((4, 7, 10)));
        assert_eq!(parse_content_range("bytes 4-10/10"), None);
    }

    #[test]
    fn catalog_metadata_keeps_link_and_shortcut_scoped() {
        assert_eq!(formato("Revista.CBZ", "application/octet-stream"), "cbz");
        assert_eq!(formato("Revista", "application/vnd.comicbook-rar"), "cbr");
        assert_eq!(formato("Arquivo.pdf", SHORTCUT), "atalho");
        let fake = Some("https://drive.google.com.example.test/file");
        assert_eq!(
            link_original("FILE_ID", fake),
            "https://drive.google.com/open?id=FILE_ID"
        );
        let real = "https://drive.google.com/file/d/FILE_ID/view";
        assert_eq!(link_original("FILE_ID", Some(real)), real);
        assert!(is_drive_rate_limit(
            br#"{"error":{"errors":[{"reason":"userRateLimitExceeded"}]}}"#
        ));
        assert!(!is_drive_rate_limit(
            br#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
        ));
        assert!(drive_media_request(
            &Url::parse("https://www.googleapis.com/drive/v3/files/FILE_ID?alt=media").unwrap()
        ));
        assert!(!drive_media_request(&Url::parse(TOKEN_URL).unwrap()));
        assert!(drive_media_destination(
            &Url::parse("https://drive.usercontent.google.com/download?id=FILE_ID").unwrap()
        ));
        assert!(!drive_media_destination(
            &Url::parse("https://drive.usercontent.google.com.example.test/download").unwrap()
        ));
    }

    #[test]
    fn download_publico_aceita_apenas_o_arquivo_do_link_oficial() {
        let parse = |url| Url::parse(url).unwrap();
        assert!(drive_public_download(
            &parse("https://drive.google.com/uc?id=FILE_ID&export=download"),
            "FILE_ID"
        ));
        for url in [
            "https://drive.google.com/uc?id=OTHER_FILE",
            "https://drive.usercontent.google.com/download?id=FILE_ID&id=OTHER_FILE",
            "https://drive.usercontent.google.com/download?id=FILE_ID&acknowledgeAbuse=true",
            "https://drive.usercontent.google.com.example.test/download?id=FILE_ID",
            "https://drive.google.com:8443/uc?id=FILE_ID",
        ] {
            assert!(!drive_public_download(&parse(url), "FILE_ID"));
        }
    }

    #[test]
    fn public_api_key_uses_a_sensitive_header_and_sanitizes_provider_errors() {
        let key = api_key_header("\u{feff} chave_do_projeto-123\r\n").unwrap();
        assert_eq!(key, "chave_do_projeto-123");
        assert!(key.is_sensitive());
        assert_eq!(
            api_key_header("chave\r\nheader: nenhum"),
            Err(AcervoError::Configuracao)
        );
        assert!(is_drive_configuration_error(
            br#"{"error":{"details":[{"reason":"API_KEY_INVALID"}]}}"#
        ));
        assert!(!is_drive_configuration_error(
            br#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
        ));
    }

    #[tokio::test]
    async fn local_pdf_streams_partial_and_reports_unsatisfied_range() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"%PDF-pagina").unwrap();
        file.flush().unwrap();
        let acervo = Acervo::with_auth(None, Vec::new()).unwrap();
        let orig = Origem::Local(file.path().to_owned());
        let response = acervo.pdf(&orig, Some("bytes=5-8")).await.unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 5-8/11");
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "4");
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 8).await.unwrap(),
            &b"pagi"[..]
        );
        let response = acervo.pdf(&orig, Some("bytes=14-")).await.unwrap();
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */11");
    }

    fn cbz_fixture() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let settings = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, body) in [
            ("revista/10.gif", GIF2),
            ("revista/2.gif", GIF),
            ("revista/20.png", b"<html/>" as &[u8]),
            ("revista/3.svg", b"<svg/>" as &[u8]),
            ("../1.gif", GIF),
        ] {
            zip.start_file(name, settings).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.start_file("padding.bin", settings).unwrap();
        zip.write_all(&vec![0; 3 * 1024 * 1024]).unwrap();
        zip.finish().unwrap().into_inner()
    }

    struct MeasuredRead<'a> {
        cursor: Cursor<&'a [u8]>,
        count: &'a Cell<usize>,
    }

    impl Read for MeasuredRead<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let read = Read::read(&mut self.cursor, bytes)?;
            self.count.set(self.count.get() + read);
            Ok(read)
        }
    }

    impl Seek for MeasuredRead<'_> {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            Seek::seek(&mut self.cursor, from)
        }
    }

    #[test]
    fn cbz_reads_the_directory_and_selected_page_in_natural_order() {
        let fixture = cbz_fixture();
        let count = Cell::new(0);
        let reader = MeasuredRead {
            cursor: Cursor::new(&fixture),
            count: &count,
        };
        assert!(matches!(read_zip(reader, None), Ok(Conteudo::Total(3))));
        assert!(count.get() < fixture.len() / 3);
        let result = read_zip(Cursor::new(&fixture), Some(1)).unwrap();
        assert!(matches!(result, Conteudo::Imagem("image/gif", bytes) if bytes == GIF));
        let result = read_zip(Cursor::new(&fixture), Some(2)).unwrap();
        assert!(matches!(result, Conteudo::Imagem("image/gif", bytes) if bytes == GIF2));
        assert!(matches!(
            read_zip(Cursor::new(&fixture), Some(3)),
            Err(AcervoError::Arquivo)
        ));
        assert!(matches!(
            read_zip(Cursor::new(&fixture), Some(4)),
            Err(AcervoError::Inexistente)
        ));
    }

    #[cfg(windows)]
    fn rar_crc(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ if crc & 1 == 1 { 0xEDB88320 } else { 0 };
            }
        }
        !crc
    }

    #[cfg(windows)]
    fn rar_block(file: &mut impl Write, tipo: u8, flags: u16, header: &[u8], payload: &[u8]) {
        let mut block = vec![tipo];
        block.extend_from_slice(&flags.to_le_bytes());
        block.extend_from_slice(&(7 + header.len() as u16).to_le_bytes());
        block.extend_from_slice(header);
        file.write_all(&(rar_crc(&block) as u16).to_le_bytes())
            .unwrap();
        file.write_all(&block).unwrap();
        file.write_all(payload).unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_cbr_reads_only_selected_image_to_stdout() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"Rar!\x1a\x07\x00").unwrap();
        rar_block(&mut file, 0x73, 0, &[0; 6], &[]);
        for (name, body) in [("revista/10.gif", GIF2), ("revista/2.gif", GIF)] {
            let mut header = Vec::new();
            header.extend_from_slice(&(body.len() as u32).to_le_bytes());
            header.extend_from_slice(&(body.len() as u32).to_le_bytes());
            header.push(3);
            header.extend_from_slice(&rar_crc(body).to_le_bytes());
            header.extend_from_slice(&0u32.to_le_bytes());
            header.extend_from_slice(&[20, 0x30]);
            header.extend_from_slice(&(name.len() as u16).to_le_bytes());
            header.extend_from_slice(&0o100644_u32.to_le_bytes());
            header.extend_from_slice(name.as_bytes());
            rar_block(&mut file, 0x74, 0x8000, &header, body);
        }
        rar_block(&mut file, 0x7b, 0, &[], &[]);
        file.flush().unwrap();
        assert!(matches!(
            read_rar(file.path(), None).await,
            Ok(Conteudo::Total(2))
        ));
        let result = read_rar(file.path(), Some(1)).await.unwrap();
        assert!(matches!(result, Conteudo::Imagem("image/gif", bytes) if bytes == GIF));
    }

    #[tokio::test]
    async fn pastas_locais_respeitam_a_ordem_e_impedem_importacao_sem_origem() {
        let pastas =
            ler_pastas("\u{feff}# pastas do acervo\r\npasta-A\r\n\r\n pasta_B \npasta-A").unwrap();
        assert_eq!(pastas, ["pasta-A", "pasta_B"]);
        assert!(ler_pastas("https://drive.google.com/drive/folders/pasta-A").is_err());

        let acervo = Acervo::with_auth(None, Vec::new())
            .unwrap()
            .com_chave_publica("chave-apenas-para-teste")
            .unwrap();
        assert!(!acervo.drive_configured());
        assert!(matches!(
            acervo.scan(|_| {}).await,
            Err(AcervoError::Configuracao)
        ));
    }
}
