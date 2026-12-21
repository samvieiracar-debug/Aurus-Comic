use std::sync::{Arc, Mutex, RwLock};

use axum::{
    Extension, Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower_http::compression::CompressionLayer;

use crate::{
    acervo::{Acervo, AcervoError, Origem, ProgressoScan},
    auth::{self, Sessao},
    banco::{ArquivoLeitura, Banco},
    catalogo_local::CatalogoLocal,
    credencial,
    erro::{Erro, Resultado},
    metadados::Metadados,
};

type EstadoApp = State<Arc<Estante>>;

pub struct Estante {
    pub banco: Banco,
    pub(crate) acervo: RwLock<Acervo>,
    pub operacao_drive: tokio::sync::Mutex<()>,
    pub metadados: Metadados,
    pub catalogo_local: CatalogoLocal,
    pub sync: Mutex<EstadoSync>,
    pub limite_login: Mutex<auth::LimiteLogin>,
    pub hash_ausente: String,
    pub origem: OrigemWeb,
}

pub struct OrigemWeb {
    pub local: String,
    pub externa: Option<String>,
}

impl OrigemWeb {
    pub fn configurada(&self) -> &str {
        self.externa.as_deref().unwrap_or(&self.local)
    }

    fn requisicao(&self, headers: &HeaderMap) -> Option<&str> {
        let host = headers.get(header::HOST)?.to_str().ok()?;
        [Some(self.local.as_str()), self.externa.as_deref()]
            .into_iter()
            .flatten()
            .find(|origem| {
                origem
                    .split_once("://")
                    .is_some_and(|(_, autoridade)| autoridade.eq_ignore_ascii_case(host))
            })
    }

    fn https(&self, headers: &HeaderMap) -> bool {
        self.externa
            .as_deref()
            .is_some_and(|externa| self.requisicao(headers) == Some(externa))
    }

    fn pode_alterar(origem: &str, headers: &HeaderMap) -> bool {
        !headers
            .get(header::ORIGIN)
            .is_some_and(|valor| valor.as_bytes() != origem.as_bytes())
            && !headers
                .get("sec-fetch-site")
                .is_some_and(|valor| valor.as_bytes() == b"cross-site")
    }
}

#[cfg(test)]
#[test]
fn acesso_local_e_remoto_usam_a_origem_e_o_cookie_do_proprio_endereco() {
    let config = OrigemWeb {
        local: "http://127.0.0.1:4317".into(),
        externa: Some("https://estante.example.org".into()),
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:4317"));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://127.0.0.1:4317"),
    );
    assert!(OrigemWeb::pode_alterar(
        config.requisicao(&headers).unwrap(),
        &headers
    ));
    assert!(!config.https(&headers));

    headers.insert(
        header::HOST,
        HeaderValue::from_static("estante.example.org"),
    );
    assert!(!OrigemWeb::pode_alterar(
        config.requisicao(&headers).unwrap(),
        &headers
    ));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://estante.example.org"),
    );
    assert!(OrigemWeb::pode_alterar(
        config.requisicao(&headers).unwrap(),
        &headers
    ));
    assert!(config.https(&headers));

    headers.insert(
        header::HOST,
        HeaderValue::from_static("origem-nao-configurada.example.org"),
    );
    assert_eq!(config.requisicao(&headers), None);
}

impl Estante {
    pub fn acervo(&self) -> Acervo {
        self.acervo
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[derive(Clone, Serialize)]
pub struct EstadoSync {
    state: &'static str,
    last_success: Option<String>,
    error: Option<String>,
    progress: ProgressoScan,
}

impl EstadoSync {
    pub fn novo(last_success: Option<String>) -> Self {
        Self {
            state: if last_success.is_some() {
                "done"
            } else {
                "idle"
            },
            last_success,
            error: None,
            progress: ProgressoScan::default(),
        }
    }
}

pub fn rotas() -> Router<Arc<Estante>> {
    Router::new()
        .route(
            "/health",
            get(|State(app): EstadoApp| async move {
                Json(json!({"status":"ok","app":"estante-hq","origin":app.origem.configurada()}))
            }),
        )
        .route("/session", get(estado_sessao))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/catalog", get(catalogo).layer(CompressionLayer::new()))
        .route("/admin/sync-status", get(estado_sincronizacao))
        .route("/issues/{id}/cover", get(capa))
        .route("/files/{id}/cover", get(capa_arquivo))
        .route("/files/covers", get(capas_arquivos))
        .route("/files/{id}/metadata", get(ficha_arquivo))
        .nest("/issues", rotas_leitura(IdLeitura::Editorial))
        .nest("/files", rotas_leitura(IdLeitura::Arquivo))
        .route("/lists", post(criar_lista))
        .route("/lists/import", post(importar_lista))
        .route("/lists/{id}", delete(excluir_lista))
        .route("/lists/{id}/export", get(exportar_lista))
        .route(
            "/lists/{id}/issues/{item}",
            put(lista_edicao).layer(Extension(IdLeitura::Editorial)),
        )
        .route(
            "/lists/{id}/files/{item}",
            put(lista_edicao).layer(Extension(IdLeitura::Arquivo)),
        )
        .route("/admin/sync", post(atualizar))
        .route("/admin/drive-key", put(configurar_drive))
        .route("/admin/users", get(usuarios).post(criar_leitor))
        .route("/admin/users/{id}", patch(editar_leitor))
        .route("/admin/files", get(arquivos))
        .route("/admin/metron", get(buscar_metadados))
        .route("/admin/metadata", get(buscar_metadados))
        .route("/admin/files/{id}/link", post(vincular).delete(desvincular))
        .route("/admin/files/{id}/import", post(importar_metadados))
        .route("/admin/issues/{id}", patch(editar_edicao))
        .fallback(|| async { Erro::ausente("Rota da estante não encontrada.") })
}

#[derive(Clone, Copy)]
enum IdLeitura {
    Editorial,
    Arquivo,
}

impl IdLeitura {
    fn arquivo(self, banco: &Banco, id: i64) -> Resultado<i64> {
        match self {
            Self::Editorial => banco.id_arquivo_edicao(id),
            Self::Arquivo => Ok(id),
        }
    }
}

fn rotas_leitura(tipo: IdLeitura) -> Router<Arc<Estante>> {
    Router::new()
        .route("/{id}/content", get(pdf))
        .route("/{id}/pages", get(paginas))
        .route("/{id}/pages/{pagina}", get(pagina))
        .route("/{id}/favorite", put(favorito))
        .route("/{id}/progress", put(progresso).delete(ocultar_progresso))
        .layer(Extension(tipo))
}

pub async fn cabecalhos(State(app): EstadoApp, req: Request, next: Next) -> Response {
    let metodo = req.method();
    let dados_privados = req.uri().path().starts_with("/api/");
    let Some(origem) = app.origem.requisicao(req.headers()) else {
        return Erro::novo(
            StatusCode::FORBIDDEN,
            "Este endereço não está configurado na Estante.",
        )
        .into_response();
    };
    if !matches!(*metodo, Method::GET | Method::HEAD | Method::OPTIONS)
        && !OrigemWeb::pode_alterar(origem, req.headers())
    {
        return Erro::novo(
            StatusCode::FORBIDDEN,
            "Abra a Estante pelo endereço em que você vai entrar.",
        )
        .into_response();
    }
    let https = origem.starts_with("https://");
    let mut resposta = next.run(req).await;
    let cab = resposta.headers_mut();
    cab.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    cab.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    cab.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    cab.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
         font-src 'self' data: blob:; connect-src 'self'; worker-src 'self' blob:; frame-ancestors 'none'; \
         base-uri 'self'; form-action 'self'; object-src 'none'"
    ));
    if dados_privados {
        cab.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    }
    if https {
        cab.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    resposta
}

fn sessao(app: &Estante, headers: &HeaderMap) -> Resultado<Sessao> {
    auth::sessao(&app.banco, headers, app.origem.https(headers))?.ok_or_else(Erro::login)
}

fn leitor(app: &Estante, headers: &HeaderMap) -> Resultado<Sessao> {
    let sessao = sessao(app, headers)?;
    if !sessao.usuario.pode_ler() {
        return Err(Erro::negado());
    }
    Ok(sessao)
}

fn admin(app: &Estante, headers: &HeaderMap) -> Resultado<Sessao> {
    let sessao = sessao(app, headers)?;
    if !sessao.usuario.admin() {
        return Err(Erro::negado());
    }
    Ok(sessao)
}

fn texto(valor: &str, bytes: usize, rotulo: &str) -> Resultado<()> {
    if valor.len() > bytes {
        return Err(Erro::invalido(&format!(
            "{rotulo} ultrapassou o tamanho permitido."
        )));
    }
    Ok(())
}

fn dados_sessao(app: &Estante, usuario: Option<crate::banco::Usuario>) -> Json<Value> {
    Json(
        json!({"user":usuario,"drive_configured":app.acervo().drive_configured(),
        "metron_configured":app.metadados.metron_configurado()}),
    )
}

async fn estado_sessao(State(app): EstadoApp, headers: HeaderMap) -> Resultado<Json<Value>> {
    let usuario =
        auth::sessao(&app.banco, &headers, app.origem.https(&headers))?.map(|s| s.usuario);
    Ok(dados_sessao(&app, usuario))
}

#[derive(Deserialize)]
struct Login {
    username: String,
    password: String,
}

async fn login(
    State(app): EstadoApp,
    headers: HeaderMap,
    Json(pedido): Json<Login>,
) -> Resultado<Response> {
    let nome = pedido.username.trim().to_ascii_lowercase();
    auth::nome_valido(&nome)?;
    texto(&pedido.password, 256, "A senha")?;
    app.limite_login
        .lock()
        .map_err(|_| Erro::interno())?
        .permitir(&nome)?;
    let credencial = app.banco.credencial(&nome)?;
    let (usuario, hash) = if let Some((usuario, hash)) = credencial {
        (Some(usuario), hash)
    } else {
        (None, app.hash_ausente.clone())
    };
    let ok = tokio::task::spawn_blocking(move || auth::verificar_senha(&pedido.password, &hash))
        .await
        .map_err(|_| Erro::interno())?;
    let usuario = usuario
        .filter(|_| ok)
        .ok_or_else(|| Erro::novo(StatusCode::UNAUTHORIZED, "Usuário ou senha inválidos."))?;
    app.limite_login
        .lock()
        .map_err(|_| Erro::interno())?
        .liberar(&nome);
    let https = app.origem.https(&headers);
    if let Some(anterior) = auth::chave_cabecalho(&headers, https) {
        app.banco.sair(&anterior)?;
    }
    let token = auth::novo_token();
    app.banco
        .criar_sessao(&auth::hash_token(&token), usuario.id, auth::DURACAO_SESSAO)?;
    Ok((
        [(
            header::SET_COOKIE,
            auth::cookie(&token, https, auth::DURACAO_SESSAO),
        )],
        dados_sessao(&app, Some(usuario)),
    )
        .into_response())
}

async fn logout(State(app): EstadoApp, headers: HeaderMap) -> Resultado<Response> {
    let https = app.origem.https(&headers);
    if let Some(chave) = auth::chave_cabecalho(&headers, https) {
        app.banco.sair(&chave)?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, auth::cookie("", https, 0))],
    )
        .into_response())
}

async fn catalogo(State(app): EstadoApp, headers: HeaderMap) -> Resultado<Json<Value>> {
    let usuario = sessao(&app, &headers)?.usuario;
    let (edicoes, listas) = if usuario.pode_ler() {
        let id = usuario.id;
        let banco = app.banco.clone();
        let local = app.catalogo_local.clone();
        tokio::task::spawn_blocking(move || -> Resultado<_> {
            let mut edicoes = banco.catalogo(id)?;
            if local.disponivel() && local.datar_edicoes(&mut edicoes).is_err() {
                eprintln!(
                    "As datas de publicação da base local do GCD não puderam ser consultadas."
                );
            }
            Ok((edicoes, banco.listas(id)?))
        })
        .await
        .map_err(|_| Erro::interno())??
    } else {
        (Vec::new(), Vec::new())
    };
    let arquivos_disponiveis = usuario
        .admin()
        .then(|| app.banco.arquivos_disponiveis())
        .transpose()?;
    let sync = app.sync.lock().map_err(|_| Erro::interno())?.clone();
    Ok(Json(
        json!({"issues":edicoes,"lists":listas,"drive_configured":app.acervo().drive_configured(),
        "metron_configured":app.metadados.metron_configurado(),"sync":sync,"available_files":arquivos_disponiveis,"drive_key_from_env":usuario.admin().then(credencial::configurada_pelo_ambiente),"active_preparations":usuario.admin().then(||app.acervo().preparacoes_temporarias())}),
    ))
}

async fn estado_sincronizacao(
    State(app): EstadoApp,
    headers: HeaderMap,
) -> Resultado<Json<EstadoSync>> {
    admin(&app, &headers)?;
    Ok(Json(app.sync.lock().map_err(|_| Erro::interno())?.clone()))
}

fn origem_arquivo(arquivo: &ArquivoLeitura, sessao: Sessao) -> Origem {
    Origem::DriveNaSessao {
        id: arquivo.drive_id.clone(),
        sessao: sessao.chave,
    }
}

async fn versao_atual(
    app: &Estante,
    origem: &Origem,
    arquivo: &ArquivoLeitura,
) -> Resultado<String> {
    let versao = app
        .acervo()
        .versao_atual(origem)
        .await
        .map_err(|e| Erro::from(e.into_response()))?;
    Ok(versao
        .map(|versao| auth::hash_token(&format!("{}:{versao}", arquivo.drive_id)))
        .unwrap_or_else(|| arquivo.versao.clone()))
}

fn indicar_versao(resposta: &mut Response, versao: &str) {
    if let Ok(valor) = HeaderValue::from_str(versao) {
        resposta.headers_mut().insert("x-estante-versao", valor);
    }
    if !resposta.headers().contains_key(header::ETAG)
        && let Ok(valor) = HeaderValue::from_str(&format!("\"{versao}\""))
    {
        resposta.headers_mut().insert(header::ETAG, valor);
    }
}

fn se_preparo(app: &Estante, id: i64, resposta: &Response) -> Resultado<()> {
    if resposta
        .headers()
        .get("x-estante-modo-leitura")
        .is_some_and(|v| v.as_bytes() == b"temporario")
    {
        app.banco.marcar_preparo(id)?;
    }
    Ok(())
}

async fn capa(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Resultado<Response> {
    leitor(&app, &headers)?;
    let url = app.banco.capa(id)?;
    let metadados = app.banco.metadados_edicao(id)?;
    let resposta = if metadados.0 == "gcd" {
        let externa = metadados.1.parse::<u64>().map_err(|_| Erro::interno())?;
        app.metadados.capa_gcd(externa, &url).await
    } else {
        app.metadados.capa(&url).await
    };
    resposta.map_err(|e| Erro::from(e.into_response()))
}

async fn capa_arquivo(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Resultado<Response> {
    leitor(&app, &headers)?;
    let (mime, imagem) = app.banco.capa_arquivo(id)?;
    let tipo = HeaderValue::from_str(&mime).map_err(|_| Erro::interno())?;
    Ok(([(header::CONTENT_TYPE, tipo)], imagem).into_response())
}

#[derive(Deserialize)]
struct LoteCapas {
    ids: String,
}

async fn capas_arquivos(
    State(app): EstadoApp,
    headers: HeaderMap,
    Query(lote): Query<LoteCapas>,
) -> Resultado<Response> {
    leitor(&app, &headers)?;
    const MAX_CAPAS: usize = 12;
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    if lote.ids.len() > MAX_CAPAS * 20 {
        return Err(Erro::invalido("Envie até 12 IDs de arquivo por lote."));
    }
    let ids: Vec<_> = lote
        .ids
        .split(',')
        .map(|valor| valor.parse::<i64>().ok().filter(|id| *id > 0))
        .collect::<Option<_>>()
        .filter(|ids: &Vec<i64>| !ids.is_empty() && ids.len() <= MAX_CAPAS)
        .ok_or_else(|| Erro::invalido("Envie até 12 IDs de arquivo por lote."))?;
    let banco = app.banco.clone();
    let capas = tokio::task::spawn_blocking(move || banco.capas_arquivos(&ids))
        .await
        .map_err(|_| Erro::interno())??;
    let separador = format!("aurus-{:032x}", rand::random::<u128>());
    let mut corpo = Vec::new();
    for capa in capas {
        if corpo.len() + capa.imagem.len() > MAX_BYTES
            || !matches!(
                capa.mime.as_str(),
                "image/jpeg" | "image/png" | "image/webp"
            )
        {
            continue;
        }
        corpo.extend_from_slice(format!("--{separador}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"capa\"\r\nContent-Type: {}\r\n\r\n", capa.id, capa.mime).as_bytes());
        corpo.extend(capa.imagem);
        corpo.extend_from_slice(b"\r\n");
    }
    corpo.extend_from_slice(format!("--{separador}--\r\n").as_bytes());
    let tipo = format!("multipart/form-data; boundary={separador}");
    Ok(([(header::CONTENT_TYPE, tipo)], corpo).into_response())
}

#[derive(Deserialize)]
struct ConsultaFicha {
    #[serde(default)]
    online: bool,
}

async fn ficha_arquivo(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(consulta): Query<ConsultaFicha>,
) -> Resultado<Json<Value>> {
    leitor(&app, &headers)?;
    let Some(gcd_id) = app.banco.referencia_gcd(id)? else {
        return Ok(Json(json!({})));
    };
    let local = app.catalogo_local.clone();
    let mut ficha = tokio::task::spawn_blocking(move || local.ficha(gcd_id))
        .await
        .map_err(|_| Erro::interno())??;
    if let Some(cacheada) = app.metadados.ficha_gcd_cacheada(gcd_id).await {
        ficha.completar(cacheada);
    }
    if consulta.online
        && (ficha.description.is_empty() || ficha.writers.is_empty() || ficha.artists.is_empty())
    {
        let online = app
            .metadados
            .ficha_gcd(gcd_id)
            .await
            .map_err(|e| Erro::from(e.into_response()))?;
        ficha.completar(online);
    }
    Ok(Json(
        json!({"details":ficha,"gcd_url":format!("https://www.comics.org/issue/{gcd_id}/")}),
    ))
}

async fn pdf(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path(id): Path<i64>,
) -> Resultado<Response> {
    let sessao = leitor(&app, &headers)?;
    let arquivo = app.banco.arquivo_leitura(tipo.arquivo(&app.banco, id)?)?;
    if arquivo.formato != "pdf" {
        return Err(Erro::ausente("Esta edição usa outro formato de leitura."));
    }
    let range = headers
        .get(header::RANGE)
        .map(|v| v.to_str())
        .transpose()
        .map_err(|_| Erro::invalido("Intervalo de bytes inválido."))?;
    let origem = origem_arquivo(&arquivo, sessao);
    let versao = versao_atual(&app, &origem, &arquivo).await?;
    let mut resposta = app
        .acervo()
        .pdf(&origem, range)
        .await
        .map_err(|e| Erro::from(e.into_response()))?;
    indicar_versao(&mut resposta, &versao);
    Ok(resposta)
}

async fn paginas(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path(id): Path<i64>,
) -> Resultado<Json<Value>> {
    let sessao = leitor(&app, &headers)?;
    let id = tipo.arquivo(&app.banco, id)?;
    let arquivo = app.banco.arquivo_leitura(id)?;
    if !matches!(arquivo.formato.as_str(), "cbz" | "cbr") {
        return Err(Erro::ausente("Esta edição usa outro formato de leitura."));
    }
    let origem = origem_arquivo(&arquivo, sessao);
    let versao = versao_atual(&app, &origem, &arquivo).await?;
    let (total, modo) = match app
        .acervo()
        .paginas_com_modo(&origem, &arquivo.formato)
        .await
    {
        Ok(manifesto) => manifesto,
        Err(erro) => {
            let resposta = erro.into_response();
            if matches!(
                resposta.status(),
                StatusCode::UNPROCESSABLE_ENTITY
                    | StatusCode::PAYLOAD_TOO_LARGE
                    | StatusCode::UNSUPPORTED_MEDIA_TYPE
            ) {
                app.banco.marcar_preparo(id)?;
            }
            return Err(Erro::from(resposta));
        }
    };
    if modo == "temporario" {
        app.banco.marcar_preparo(id)?;
    }
    Ok(Json(
        json!({"total":total,"version":versao,"reading_mode":modo}),
    ))
}

async fn pagina(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path((id, numero)): Path<(i64, usize)>,
) -> Resultado<Response> {
    let sessao = leitor(&app, &headers)?;
    let id = tipo.arquivo(&app.banco, id)?;
    let arquivo = app.banco.arquivo_leitura(id)?;
    if numero == 0 || !matches!(arquivo.formato.as_str(), "cbz" | "cbr") {
        return Err(Erro::ausente("Página indisponível neste formato."));
    }
    let origem = origem_arquivo(&arquivo, sessao);
    let versao = versao_atual(&app, &origem, &arquivo).await?;
    let mut resposta = app
        .acervo()
        .pagina(&origem, &arquivo.formato, numero)
        .await
        .map_err(|e| Erro::from(e.into_response()))?;
    se_preparo(&app, id, &resposta)?;
    indicar_versao(&mut resposta, &versao);
    Ok(resposta)
}

#[derive(Deserialize)]
struct Favorito {
    favorite: bool,
}
async fn favorito(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path(id): Path<i64>,
    Json(dados): Json<Favorito>,
) -> Resultado<StatusCode> {
    let sessao = leitor(&app, &headers)?;
    app.banco.favorito(
        sessao.usuario.id,
        tipo.arquivo(&app.banco, id)?,
        dados.favorite,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Progresso {
    page: u32,
    total: u32,
    mode: String,
    #[serde(default)]
    revision: u32,
}
async fn progresso(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path(id): Path<i64>,
    Json(dados): Json<Progresso>,
) -> Resultado<StatusCode> {
    let sessao = leitor(&app, &headers)?;
    if dados.page == 0
        || dados.page > dados.total
        || dados.total > 100_000
        || !matches!(dados.mode.as_str(), "single" | "spread")
    {
        return Err(Erro::invalido("Página, total ou modo de leitura inválido."));
    }
    app.banco.progresso(
        sessao.usuario.id,
        tipo.arquivo(&app.banco, id)?,
        dados.page,
        dados.total,
        &dados.mode,
        dados.revision,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

async fn ocultar_progresso(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path(id): Path<i64>,
) -> Resultado<Json<Value>> {
    let sessao = leitor(&app, &headers)?;
    let revisao = app
        .banco
        .ocultar_progresso(sessao.usuario.id, tipo.arquivo(&app.banco, id)?)?;
    Ok(Json(json!({"revision":revisao})))
}

#[derive(Deserialize)]
struct NomeLista {
    name: String,
}

#[derive(Deserialize, Serialize)]
struct ListaPortatil {
    format: String,
    version: u32,
    name: String,
    items: Vec<String>,
}

async fn exportar_lista(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Resultado<Json<ListaPortatil>> {
    let usuario = leitor(&app, &headers)?.usuario.id;
    let (name, items) = app.banco.exportar_lista(usuario, id)?;
    Ok(Json(ListaPortatil {
        format: "aurus-comic-list".into(),
        version: 1,
        name,
        items,
    }))
}

async fn importar_lista(
    State(app): EstadoApp,
    headers: HeaderMap,
    Json(mut dados): Json<ListaPortatil>,
) -> Resultado<(StatusCode, Json<Value>)> {
    let usuario = leitor(&app, &headers)?.usuario.id;
    let nome = dados.name.trim();
    texto(nome, 100, "O nome da lista")?;
    if dados.format != "aurus-comic-list"
        || dados.version != 1
        || nome.is_empty()
        || dados.items.len() > 20_000
        || dados.items.iter().any(|id| {
            id.is_empty()
                || id.len() > 150
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return Err(Erro::invalido(
            "Escolha um JSON de lista exportado pelo Aurus Comic.",
        ));
    }
    let mut vistos = std::collections::HashSet::new();
    dados.items.retain(|id| vistos.insert(id.clone()));
    let lista = app.banco.importar_lista(usuario, nome, &dados.items)?;
    Ok((StatusCode::CREATED, Json(lista)))
}

async fn criar_lista(
    State(app): EstadoApp,
    headers: HeaderMap,
    Json(dados): Json<NomeLista>,
) -> Resultado<(StatusCode, Json<Value>)> {
    let sessao = leitor(&app, &headers)?;
    let nome = dados.name.trim();
    texto(nome, 100, "O nome da lista")?;
    if nome.is_empty() {
        return Err(Erro::invalido("Dê um nome à lista."));
    }
    Ok((
        StatusCode::CREATED,
        Json(app.banco.criar_lista(sessao.usuario.id, nome)?),
    ))
}

async fn excluir_lista(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Resultado<StatusCode> {
    let sessao = leitor(&app, &headers)?;
    app.banco.excluir_lista(sessao.usuario.id, id)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ListaEdicao {
    present: bool,
}
async fn lista_edicao(
    State(app): EstadoApp,
    headers: HeaderMap,
    Extension(tipo): Extension<IdLeitura>,
    Path((lista, edicao)): Path<(i64, i64)>,
    Json(dados): Json<ListaEdicao>,
) -> Resultado<StatusCode> {
    let sessao = leitor(&app, &headers)?;
    app.banco.lista_edicao(
        sessao.usuario.id,
        lista,
        tipo.arquivo(&app.banco, edicao)?,
        dados.present,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

pub fn sincronizar(app: Arc<Estante>) -> Resultado<bool> {
    let _operacao = app.operacao_drive.try_lock().map_err(|_| {
        Erro::novo(
            StatusCode::CONFLICT,
            "A conexão do Drive está sendo configurada.",
        )
    })?;
    iniciar_sincronizacao(app.clone())
}

pub fn preencher_metadados(app: &Estante) {
    if !app.catalogo_local.disponivel() {
        return;
    }
    let banco = app.banco.clone();
    let local = app.catalogo_local.clone();
    tokio::task::spawn_blocking(move || {
        let aplicar = || -> Resultado<usize> {
            let arquivos = banco.arquivos_sem_metadados()?;
            let vinculos = local.vinculos_exatos(arquivos)?;
            banco.aplicar_metadados_locais(&vinculos)
        };
        match aplicar() {
            Ok(0) => {}
            Ok(total) => println!("GCD local: {total} arquivos receberam dados editoriais."),
            Err(_) => eprintln!("A base local de metadados não pôde ser consultada."),
        }
    });
}

fn mensagem_drive(erro: AcervoError) -> &'static str {
    match erro {
        AcervoError::Configuracao => {
            "A chave do Google Drive é inválida ou a API não está liberada para ela."
        }
        AcervoError::Permissao | AcervoError::Inexistente => {
            "A credencial não conseguiu acessar as pastas configuradas no Google Drive."
        }
        _ => "O Google Drive não concluiu a consulta. Tente novamente.",
    }
}

fn iniciar_sincronizacao(app: Arc<Estante>) -> Resultado<bool> {
    let acervo = app.acervo();
    if !acervo.pastas_configuradas() {
        return Err(Erro::invalido(
            "Informe os IDs das pastas em dados/pastas-drive.txt e reabra a estante.",
        ));
    }
    if !acervo.drive_configured() {
        return Err(Erro::novo(
            StatusCode::SERVICE_UNAVAILABLE,
            "Configure a chave do Drive para pastas públicas ou a autorização do Google para pastas privadas.",
        ));
    }
    {
        let mut estado = app.sync.lock().map_err(|_| Erro::interno())?;
        if estado.state == "running" {
            return Ok(false);
        }
        estado.state = "running";
        estado.error = None;
        estado.progress = ProgressoScan::default();
    }
    println!("Google Drive: importando os arquivos das pastas configuradas.");
    tokio::spawn(async move {
        let resultado = match acervo
            .scan(|progress| {
                if let Ok(mut estado) = app.sync.lock() {
                    estado.progress = progress;
                }
                if progress.pastas != 0 && progress.pastas % 50 == 0 {
                    println!(
                        "Google Drive: {} pastas consultadas, {} arquivos encontrados.",
                        progress.pastas, progress.arquivos
                    );
                }
            })
            .await
        {
            Ok(arquivos) => {
                let banco = app.banco.clone();
                match tokio::task::spawn_blocking(move || banco.trocar_arquivos(arquivos)).await {
                    Ok(Ok(data)) => Ok(data),
                    _ => Err("O índice local não pôde ser salvo. A última atualização bem-sucedida continua disponível.".into()),
                }
            }
            Err(erro) => Err(mensagem_drive(erro).to_owned()),
        };
        if resultado.is_ok() {
            preencher_metadados(&app);
        }
        if let Ok(mut estado) = app.sync.lock() {
            match resultado {
                Ok(data) => {
                    estado.state = "done";
                    estado.last_success = Some(data);
                    println!(
                        "Google Drive: {} arquivos indexados em {} pastas. Pastas sem acesso: {}.",
                        estado.progress.arquivos, estado.progress.pastas, estado.progress.ignoradas
                    );
                }
                Err(mensagem) => {
                    eprintln!("Google Drive: {mensagem}");
                    estado.state = "error";
                    estado.error = Some(mensagem);
                }
            }
        }
    });
    Ok(true)
}

async fn atualizar(State(app): EstadoApp, headers: HeaderMap) -> Resultado<StatusCode> {
    admin(&app, &headers)?;
    sincronizar(app)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct NovaChaveDrive {
    api_key: String,
}

async fn configurar_drive(
    State(app): EstadoApp,
    headers: HeaderMap,
    Json(dados): Json<NovaChaveDrive>,
) -> Resultado<StatusCode> {
    admin(&app, &headers)?;
    let _operacao = app.operacao_drive.try_lock().map_err(|_| {
        Erro::novo(
            StatusCode::CONFLICT,
            "Já há uma configuração do Drive em andamento.",
        )
    })?;
    if credencial::configurada_pelo_ambiente() {
        return Err(Erro::novo(
            StatusCode::CONFLICT,
            "A conexão está definida por variável de ambiente. Remova essa configuração antes de salvar uma chave pelo painel.",
        ));
    }
    if app.sync.lock().map_err(|_| Erro::interno())?.state == "running" {
        return Err(Erro::novo(
            StatusCode::CONFLICT,
            "Aguarde o fim da importação em andamento para trocar a chave.",
        ));
    }

    let acervo = app.acervo();
    if !acervo.pastas_configuradas() {
        return Err(Erro::invalido(
            "Informe os IDs das pastas em dados/pastas-drive.txt e reabra a estante.",
        ));
    }
    let chave = credencial::validar_chave(&dados.api_key)?;
    let novo = acervo
        .com_chave_publica(chave)
        .map_err(|e| Erro::invalido(mensagem_drive(e)))?;
    novo.validar_pastas_publicas().await.map_err(|e| {
        let status = match e {
            AcervoError::Configuracao | AcervoError::Permissao | AcervoError::Inexistente => {
                StatusCode::BAD_REQUEST
            }
            _ => StatusCode::BAD_GATEWAY,
        };
        Erro::novo(status, mensagem_drive(e))
    })?;
    credencial::salvar(chave.to_owned()).await?;
    *app.acervo
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = novo;
    iniciar_sincronizacao(app.clone())?;
    Ok(StatusCode::ACCEPTED)
}

async fn usuarios(
    State(app): EstadoApp,
    headers: HeaderMap,
) -> Resultado<Json<Vec<crate::banco::Usuario>>> {
    admin(&app, &headers)?;
    Ok(Json(app.banco.usuarios()?))
}

#[derive(Deserialize)]
struct NovoLeitor {
    username: String,
    password: String,
    catalog_access: bool,
}
async fn criar_leitor(
    State(app): EstadoApp,
    headers: HeaderMap,
    Json(dados): Json<NovoLeitor>,
) -> Resultado<(StatusCode, Json<crate::banco::Usuario>)> {
    admin(&app, &headers)?;
    let nome = dados.username.trim().to_ascii_lowercase();
    auth::nome_valido(&nome)?;
    auth::senha_valida(&dados.password)?;
    let hash = tokio::task::spawn_blocking(move || auth::hash_senha(&dados.password))
        .await
        .map_err(|_| Erro::interno())??;
    Ok((
        StatusCode::CREATED,
        Json(
            app.banco
                .criar_usuario(&nome, &hash, "reader", dados.catalog_access)?,
        ),
    ))
}

#[derive(Deserialize)]
struct AlterarLeitor {
    enabled: bool,
    catalog_access: bool,
}
async fn editar_leitor(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(dados): Json<AlterarLeitor>,
) -> Resultado<StatusCode> {
    admin(&app, &headers)?;
    app.banco
        .editar_leitor(id, dados.enabled, dados.catalog_access)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct FiltroArquivos {
    q: Option<String>,
    page: Option<u32>,
    state: Option<String>,
}

async fn arquivos(
    State(app): EstadoApp,
    headers: HeaderMap,
    Query(filtro): Query<FiltroArquivos>,
) -> Resultado<Json<Value>> {
    admin(&app, &headers)?;
    let termo = filtro.q.as_deref().unwrap_or("").trim();
    texto(termo, 250, "O filtro")?;
    let pagina = filtro.page.unwrap_or(1).max(1);
    let estado = filtro.state.as_deref().unwrap_or("");
    if !matches!(estado, "" | "linked" | "unlinked") {
        return Err(Erro::invalido("Filtro de vínculo inválido."));
    }
    let (total, arquivos) = app.banco.arquivos(termo, pagina, estado)?;
    Ok(Json(
        json!({"files":arquivos,"total":total,"page":pagina,"page_size":40,
        "metron_configured":app.metadados.metron_configurado(),
        "gcd_local_configured":app.catalogo_local.disponivel()}),
    ))
}

#[derive(Deserialize)]
struct Busca {
    series: String,
    number: Option<String>,
    provider: Option<String>,
    country: Option<String>,
    year: Option<u16>,
}
async fn buscar_metadados(
    State(app): EstadoApp,
    headers: HeaderMap,
    Query(busca): Query<Busca>,
) -> Resultado<Json<Value>> {
    admin(&app, &headers)?;
    let titulo = busca.series.trim();
    let numero = busca.number.as_deref().unwrap_or("").trim();
    texto(titulo, 250, "O nome da série")?;
    texto(numero, 60, "O número da edição")?;
    if titulo.is_empty() {
        return Err(Erro::invalido(
            "Informe o nome da série para buscar edições.",
        ));
    }
    let fonte = busca.provider.as_deref().unwrap_or("gcd");
    if fonte == "gcd-local" {
        if !app.catalogo_local.disponivel() {
            return Err(Erro::ausente(
                "Instale a base do GCD em dados/metadados/gcd.sqlite.",
            ));
        }
        let local = app.catalogo_local.clone();
        let titulo = titulo.to_owned();
        let numero = numero.to_owned();
        let portugues = busca
            .country
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("br"));
        let resultados = tokio::task::spawn_blocking(move || {
            local.buscar(&titulo, &numero, portugues, busca.year)
        })
        .await
        .map_err(|_| Erro::interno())??;
        return Ok(Json(json!({"results":resultados})));
    }
    let consulta = match fonte {
        "gcd" => {
            app.metadados
                .buscar_gcd_filtrado(titulo, numero, busca.country.as_deref(), busca.year)
                .await
        }
        "metron" => app.metadados.buscar(titulo, numero).await,
        "open-library" => app.metadados.buscar_open_library(titulo).await,
        _ => return Err(Erro::invalido("Fonte de catálogo desconhecida.")),
    };
    let resultados = consulta.map_err(|e| Erro::from(e.into_response()))?;
    Ok(Json(json!({"results":resultados})))
}

#[derive(Deserialize)]
struct Vinculo {
    provider: Option<String>,
    external_id: Option<u64>,
    metron_id: Option<u64>,
    saga: Option<String>,
}
async fn vincular(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(dados): Json<Vinculo>,
) -> Resultado<Json<Value>> {
    admin(&app, &headers)?;
    let saga = dados.saga.as_deref().unwrap_or("").trim();
    texto(saga, 120, "A saga")?;
    let externa = dados
        .external_id
        .or(dados.metron_id)
        .filter(|id| *id > 0)
        .ok_or_else(|| Erro::invalido("Selecione uma edição da fonte antes de vincular."))?;
    let provedor = dados
        .provider
        .as_deref()
        .unwrap_or(if dados.metron_id.is_some() {
            "metron"
        } else {
            "gcd"
        });
    let consulta = match provedor {
        "gcd" => app.metadados.edicao_gcd(externa).await,
        "gcd-local" => {
            let local = app.catalogo_local.clone();
            let edicao = tokio::task::spawn_blocking(move || local.edicao(externa))
                .await
                .map_err(|_| Erro::interno())??
                .ok_or_else(|| Erro::ausente("Edição ausente na base local do GCD."))?;
            let edicao_id = app.banco.vincular(id, &edicao, saga)?;
            return Ok(Json(json!({"issue_id":edicao_id})));
        }
        "metron" => app.metadados.edicao(externa).await,
        "open-library" => app.metadados.edicao_open_library(externa).await,
        _ => return Err(Erro::invalido("Fonte de catálogo desconhecida.")),
    };
    let edicao = consulta.map_err(|e| Erro::from(e.into_response()))?;
    let edicao_id = app.banco.vincular(id, &edicao, saga)?;
    Ok(Json(json!({"issue_id":edicao_id})))
}

#[derive(Deserialize)]
struct MetadadosXml {
    xml: String,
    saga: Option<String>,
}
async fn importar_metadados(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(dados): Json<MetadadosXml>,
) -> Resultado<Json<Value>> {
    admin(&app, &headers)?;
    let saga = dados.saga.as_deref().unwrap_or("").trim();
    texto(saga, 120, "A saga")?;
    texto(&dados.xml, 512 * 1024, "O documento XML")?;
    let edicao = Metadados::importar_xml(&dados.xml).map_err(|e| Erro::from(e.into_response()))?;
    let edicao_id = app.banco.vincular(id, &edicao, saga)?;
    Ok(Json(json!({"issue_id":edicao_id})))
}

async fn desvincular(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Resultado<StatusCode> {
    admin(&app, &headers)?;
    app.banco.desvincular(id)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EditarEdicao {
    saga: String,
    needs_review: bool,
}
async fn editar_edicao(
    State(app): EstadoApp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(dados): Json<EditarEdicao>,
) -> Resultado<StatusCode> {
    admin(&app, &headers)?;
    let saga = dados.saga.trim();
    texto(saga, 120, "A saga")?;
    app.banco.editar_edicao(id, saga, dados.needs_review)?;
    Ok(StatusCode::NO_CONTENT)
}
