mod acervo;
mod api;
mod auth;
mod banco;
mod catalogo_local;
mod credencial;
#[cfg(windows)]
mod desktop;
mod erro;
mod metadados;
mod nomes;

use axum::{Router, middleware};
use std::{
    error::Error,
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};
use tower_http::services::{ServeDir, ServeFile};

use crate::{
    acervo::Acervo,
    api::{EstadoSync, Estante, OrigemWeb},
    banco::Banco,
    metadados::Metadados,
};

fn configuracao() -> Result<(PathBuf, u16, OrigemWeb), Box<dyn Error>> {
    let dados = std::env::var_os("ESTANTEHQ_DADOS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dados"));
    let porta = std::env::var("ESTANTEHQ_PORTA")
        .unwrap_or_else(|_| "4317".into())
        .parse::<u16>()?;
    if porta == 0 {
        return Err("Escolha uma porta fixa diferente de zero.".into());
    }
    let configurada = match std::env::var("ESTANTEHQ_ORIGEM_HTTPS") {
        Ok(valor) => Some(valor),
        Err(std::env::VarError::NotPresent) => {
            match std::fs::read_to_string(dados.join("origem-https.txt")) {
                Ok(valor) => Some(valor),
                Err(erro) if erro.kind() == io::ErrorKind::NotFound => None,
                Err(erro) => return Err(erro.into()),
            }
        }
        Err(erro) => return Err(erro.into()),
    };
    let externa = if let Some(origem) = configurada.as_deref() {
        let url = reqwest::Url::parse(origem.trim_start_matches('\u{feff}').trim())?;
        if url.scheme() != "https"
            || !url.has_host()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("ESTANTEHQ_ORIGEM_HTTPS precisa ser uma origem HTTPS, como https://estante.exemplo.com.".into());
        }
        Some(url.origin().ascii_serialization())
    } else {
        None
    };
    let local = format!("http://127.0.0.1:{porta}");
    Ok((dados, porta, OrigemWeb { local, externa }))
}

fn inicializar_admin(banco: &Banco) -> Result<(), Box<dyn Error>> {
    if banco
        .admin_existe()
        .map_err(|_| "Não foi possível verificar o administrador.")?
    {
        return Ok(());
    }
    println!("Crie uma conta administradora para esta estante.");
    print!("Nome de usuário [admin]: ");
    io::stdout().flush()?;
    let mut entrada = String::new();
    if io::stdin().read_line(&mut entrada)? == 0 {
        return Err("Informe o nome da conta no terminal.".into());
    }
    let nome = auth::nome_valido(if entrada.trim().is_empty() {
        "admin"
    } else {
        &entrada
    })
    .map_err(|_| "Use de 3 a 48 letras minúsculas, números, pontos, hifens ou sublinhados.")?;
    let senha = rpassword::prompt_password("Senha nova: ")?;
    auth::senha_valida(&senha)
        .map_err(|_| "Digite uma senha não vazia que ocupe até 256 bytes.")?;
    let confirmacao = rpassword::prompt_password("Confirme a senha: ")?;
    if senha != confirmacao {
        return Err("A confirmação não coincide com a senha.".into());
    }
    let hash = auth::hash_senha(&senha).map_err(|_| "Não foi possível proteger a senha.")?;
    banco
        .criar_usuario(nome, &hash, "admin", true)
        .map_err(|_| "Não foi possível cadastrar o administrador.")?;
    println!("Administrador criado.");
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let comando = std::env::args().nth(1);
    #[cfg(windows)]
    let desktop = if let Ok(executavel) = std::env::current_exe()
        && let Some(raiz) = desktop::repositorio_do_executavel(&executavel)
    {
        std::env::set_current_dir(raiz)?;
        comando.is_none()
    } else {
        false
    };
    #[cfg(not(windows))]
    let desktop = false;

    let resultado = executar(comando, desktop).await;
    if desktop && let Err(erro) = &resultado {
        eprintln!("{erro}");
        eprintln!("Pressione Enter para fechar.");
        let _ = io::stdin().read_line(&mut String::new());
    }
    resultado
}

async fn executar(comando: Option<String>, desktop: bool) -> Result<(), Box<dyn Error>> {
    if !matches!(comando.as_deref(), None | Some("servir" | "init-admin")) {
        return Err(
            "Use cargo run, ou cargo run -- init-admin para cadastrar o administrador.".into(),
        );
    }
    let (dados, porta, origem) = configuracao()?;
    #[cfg(windows)]
    let _instancia = if desktop {
        let Some(trava) =
            desktop::reservar_instancia(&dados, porta, origem.configurada(), &origem.local).await?
        else {
            return Ok(());
        };
        Some(trava)
    } else {
        None
    };
    std::fs::create_dir_all(&dados)?;
    let banco = Banco::abrir(&dados.join("estante.sqlite3"))?;
    if desktop {
        inicializar_admin(&banco)?;
    }
    if comando.as_deref() == Some("init-admin") {
        return inicializar_admin(&banco);
    }
    if !banco
        .admin_existe()
        .map_err(|_| "Não foi possível verificar o administrador.")?
    {
        return Err(
            "Crie a conta administradora com cargo run -- init-admin antes de iniciar.".into(),
        );
    }
    let acervo = Acervo::new(&dados)
        .map_err(|_| "Confira as credenciais e os IDs em dados/pastas-drive.txt.")?;
    let metadados = Metadados::new(&dados)
        .map_err(|_| "Não foi possível configurar os provedores de catálogo.")?;
    let ultima = banco
        .ultima_atualizacao()
        .map_err(|_| "Não foi possível ler o estado do catálogo.")?;
    let reutilizar_indice = ultima.is_some()
        && std::env::var("ESTANTEHQ_REUTILIZAR_INDICE").is_ok_and(|valor| valor == "1");
    let hash_ausente =
        auth::hash_senha(&auth::novo_token()).map_err(|_| "Não foi possível iniciar o login.")?;
    let estado = Arc::new(Estante {
        banco,
        acervo: RwLock::new(acervo),
        operacao_drive: tokio::sync::Mutex::new(()),
        metadados,
        catalogo_local: catalogo_local::CatalogoLocal::novo(&dados),
        sync: Mutex::new(EstadoSync::novo(ultima)),
        limite_login: Mutex::new(auth::LimiteLogin::default()),
        hash_ausente,
        origem,
    });
    api::preencher_metadados(&estado);
    if estado.acervo().drive_configured() && !reutilizar_indice {
        api::sincronizar(estado.clone())
            .map_err(|_| "Não foi possível iniciar a atualização do Drive.")?;
    }
    let app = Router::new()
        .route_service("/", ServeFile::new("static/index.html"))
        .nest("/api", api::rotas())
        .nest_service("/static", ServeDir::new("static"))
        .layer(middleware::from_fn_with_state(
            estado.clone(),
            api::cabecalhos,
        ))
        .with_state(estado.clone());
    let servidor = tokio::net::TcpListener::bind(("127.0.0.1", porta)).await?;
    println!(
        "Aurus Comic escutando em 127.0.0.1:{porta}. Endereço de uso: {}",
        estado.origem.configurada()
    );
    if !estado.acervo().drive_configured() {
        println!("Configure o acesso ao Google Drive para importar e ler as HQs.");
    }
    if desktop {
        println!(
            "Deixe esta janela aberta enquanto usa a estante. Pressione Ctrl+C para encerrar."
        );
        #[cfg(windows)]
        if let Err(erro) = desktop::abrir_navegador(&estado.origem.local) {
            eprintln!("{erro}");
        }
    }
    io::stdout().flush()?;
    axum::serve(servidor, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod testes;
