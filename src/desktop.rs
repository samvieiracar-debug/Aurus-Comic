use std::{
    error::Error,
    fs::{self, File, OpenOptions, TryLockError},
    os::windows::ffi::OsStrExt,
    path::Path,
    time::Duration,
};

use reqwest::{Client, redirect::Policy};
use serde::Deserialize;
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

pub fn repositorio_do_executavel(executavel: &Path) -> Option<&Path> {
    let pasta = executavel.parent()?;
    [Some(pasta), pasta.parent()]
        .into_iter()
        .flatten()
        .find(|raiz| raiz.join("static").join("index.html").is_file())
}

#[derive(Deserialize)]
struct Estado {
    app: String,
    status: String,
    origin: String,
}

async fn estado(cliente: &Client, url: &str) -> Option<Estado> {
    let resposta = cliente
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let estado: Estado = resposta.json().await.ok()?;
    (estado.app == "estante-hq" && estado.status == "ok").then_some(estado)
}

pub fn abrir_navegador(origem: &str) -> Result<(), Box<dyn Error>> {
    if std::env::var_os("ESTANTEHQ_SEM_NAVEGADOR").is_some_and(|v| v == "1") {
        return Ok(());
    }
    let endereco: Vec<u16> = std::ffi::OsStr::new(origem)
        .encode_wide()
        .chain([0])
        .collect();
    // ShellExecuteW abre o endereço no navegador padrão do Windows.
    let resultado = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            endereco.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if resultado as isize <= 32 {
        return Err(
            format!("O Windows não abriu o navegador automaticamente. Acesse {origem}.").into(),
        );
    }
    Ok(())
}

async fn reabrir_instancia(
    cliente: &Client,
    url: &str,
    origem_configurada: &str,
    origem_local: &str,
) -> Result<bool, Box<dyn Error>> {
    let Some(estado) = estado(cliente, url).await else {
        return Ok(false);
    };
    if estado.origin != origem_configurada {
        return Err("Há uma instância do Aurus Comic usando outro endereço nesta porta.".into());
    }
    abrir_navegador(origem_local)?;
    Ok(true)
}

pub async fn reservar_instancia(
    dados: &Path,
    porta: u16,
    origem_configurada: &str,
    origem_local: &str,
) -> Result<Option<File>, Box<dyn Error>> {
    let cliente = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_millis(800))
        .build()?;
    let url = format!("http://127.0.0.1:{porta}/api/health");
    if reabrir_instancia(&cliente, &url, origem_configurada, origem_local).await? {
        return Ok(None);
    }

    fs::create_dir_all(dados)?;
    let trava = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dados.join(format!("inicializacao-{porta}.lock")))?;
    match trava.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            println!("O Aurus Comic já está sendo iniciado em outra janela.");
            return Ok(None);
        }
        Err(TryLockError::Error(erro)) => return Err(erro.into()),
    }
    if reabrir_instancia(&cliente, &url, origem_configurada, origem_local).await? {
        return Ok(None);
    }
    Ok(Some(trava))
}
