use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::http::{HeaderMap, StatusCode, header};
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};

use crate::{
    banco::{Banco, Usuario},
    erro::{Erro, Resultado},
};

pub const DURACAO_SESSAO: i64 = 60 * 60 * 24 * 7;

pub struct Sessao {
    pub usuario: Usuario,
    pub chave: String,
}

pub fn nome_valido(nome: &str) -> Resultado<&str> {
    let nome = nome.trim();
    if !(3..=48).contains(&nome.len())
        || !nome.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_' | b'.')
        })
    {
        return Err(Erro::invalido(
            "Use de 3 a 48 letras minúsculas, números, pontos, hifens ou sublinhados no usuário.",
        ));
    }
    Ok(nome)
}

pub fn senha_valida(senha: &str) -> Resultado<()> {
    if senha.is_empty() {
        return Err(Erro::invalido("Digite uma senha."));
    }
    if senha.len() > 256 {
        return Err(Erro::invalido("A senha é longa demais."));
    }
    Ok(())
}

pub fn hash_senha(senha: &str) -> Resultado<String> {
    let sal = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(senha.as_bytes(), &sal)
        .map(|hash| hash.to_string())
        .map_err(|_| Erro::interno())
}

pub fn verificar_senha(senha: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(senha.as_bytes(), &hash)
            .is_ok()
    })
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn novo_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn chave_cabecalho(cabecalhos: &HeaderMap, https: bool) -> Option<String> {
    let nome = nome_cookie(https);
    let token = cabecalhos
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|valor| valor.to_str().ok())
        .flat_map(|lista| lista.split(';'))
        .filter_map(|par| par.trim().split_once('='))
        .find_map(|(chave, valor)| (chave == nome).then_some(valor))?;
    (token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash_token(token))
}

fn nome_cookie(https: bool) -> &'static str {
    if https {
        "__Host-estantehq"
    } else {
        "estantehq"
    }
}

pub fn cookie(token: &str, https: bool, duracao: i64) -> String {
    let secure = if https { "; Secure" } else { "" };
    format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={duracao}{secure}",
        nome_cookie(https)
    )
}

pub fn sessao(banco: &Banco, headers: &HeaderMap, https: bool) -> Resultado<Option<Sessao>> {
    let Some(chave) = chave_cabecalho(headers, https) else {
        return Ok(None);
    };
    Ok(banco
        .sessao(&chave)?
        .map(|usuario| Sessao { usuario, chave }))
}

#[derive(Default)]
pub struct LimiteLogin {
    nomes: HashMap<String, (Instant, u8)>,
    geral: Option<(Instant, u8)>,
}

impl LimiteLogin {
    pub fn permitir(&mut self, nome: &str) -> Resultado<()> {
        const INTERVALO: Duration = Duration::from_secs(60);
        let agora = Instant::now();
        self.nomes
            .retain(|_, (inicio, _)| agora.duration_since(*inicio) < INTERVALO);
        let geral = self.geral.get_or_insert((agora, 0));
        if agora.duration_since(geral.0) >= INTERVALO {
            *geral = (agora, 0);
        }
        let individual = self.nomes.entry(nome.into()).or_insert((agora, 0));
        if geral.1 >= 45 || individual.1 >= 8 {
            return Err(Erro::novo(
                StatusCode::TOO_MANY_REQUESTS,
                "Muitas tentativas de login. Aguarde um minuto.",
            ));
        }
        geral.1 += 1;
        individual.1 += 1;
        Ok(())
    }

    pub fn liberar(&mut self, nome: &str) {
        self.nomes.remove(nome);
    }
}
