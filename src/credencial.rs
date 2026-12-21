use crate::erro::{Erro, Resultado};

const VARIAVEIS: &[&str] = &[
    "ESTANTEHQ_DRIVE_API_KEY",
    "ESTANTEHQ_DRIVE_API_KEY_FILE",
    "ESTANTEHQ_DRIVE_ACCESS_TOKEN",
    "ESTANTEHQ_DRIVE_CLIENT_ID",
    "ESTANTEHQ_DRIVE_CLIENT_SECRET",
    "ESTANTEHQ_DRIVE_REFRESH_TOKEN",
    "ESTANTEHQ_DRIVE_OAUTH_FILE",
];

pub fn configurada_pelo_ambiente() -> bool {
    VARIAVEIS
        .iter()
        .any(|nome| std::env::var_os(nome).is_some_and(|valor| !valor.is_empty()))
}

pub fn validar_chave(chave: &str) -> Resultado<&str> {
    let chave = chave.trim();
    if !(24..=160).contains(&chave.len())
        || !chave
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Erro::invalido(
            "Informe uma chave de API do Google Cloud válida.",
        ));
    }
    Ok(chave)
}

#[cfg(windows)]
pub async fn salvar(chave: String) -> Resultado<()> {
    use std::process::Stdio;
    use tokio::{io::AsyncWriteExt, process::Command};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let mut processo = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "RemoteSigned",
            "-File",
            "scripts/Configurar-Chave-Drive.ps1",
            "-Substituir",
            "-ReceberPelaEntrada",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Erro::interno())?;
    let mut entrada = processo.stdin.take().ok_or_else(Erro::interno)?;
    entrada
        .write_all(chave.as_bytes())
        .await
        .map_err(|_| Erro::interno())?;
    entrada
        .write_all(b"\n")
        .await
        .map_err(|_| Erro::interno())?;
    drop(entrada);
    let status = processo.wait().await.map_err(|_| Erro::interno())?;
    if !status.success() {
        return Err(Erro::novo(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "Não foi possível salvar a chave na pasta local de credenciais.",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub async fn salvar(chave: String) -> Resultado<()> {
    use std::{io::Write, path::PathBuf};

    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let dados = std::env::var_os("ESTANTEHQ_DADOS")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("dados"));
        let pasta = dados.join("credenciais");
        std::fs::create_dir_all(&pasta)?;
        let mut novo = tempfile::NamedTempFile::new_in(&pasta)?;
        novo.write_all(chave.as_bytes())?;
        novo.persist(pasta.join("drive-api-key.txt"))
            .map_err(|e| e.error)?;
        Ok(())
    })
    .await
    .map_err(|_| Erro::interno())?
    .map_err(|_| Erro::interno())
}
