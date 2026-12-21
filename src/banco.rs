use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, params_from_iter};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    acervo::ItemDrive,
    erro::{Erro, Resultado},
    metadados::EdicaoExterna,
};

#[derive(Clone)]
pub struct Banco(Arc<Mutex<Connection>>);

#[derive(Clone, Serialize)]
pub struct Usuario {
    pub id: i64,
    pub username: String,
    pub role: String,
    pub enabled: bool,
    pub catalog_access: bool,
}

impl Usuario {
    pub fn admin(&self) -> bool {
        self.role == "admin"
    }

    pub fn pode_ler(&self) -> bool {
        self.admin() || self.catalog_access
    }
}

pub struct ArquivoLeitura {
    pub drive_id: String,
    pub formato: String,

    pub versao: String,
}

pub struct CapaArquivo {
    pub id: i64,
    pub mime: String,
    pub imagem: Vec<u8>,
}

const SELECAO_CAPAS: &str =
    "SELECT f.id,coalesce(gc.mime,'image/jpeg'),coalesce(gc.content,fc.content) FROM drive_files f
    LEFT JOIN issues i ON i.id=f.issue_id
    LEFT JOIN gcd_cover_matches cm ON cm.file_id=f.id
       AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
    LEFT JOIN gcd_covers gc ON gc.gcd_id=COALESCE(i.gcd_id,cm.gcd_id)
    LEFT JOIN file_covers fc ON fc.file_id=f.id AND fc.version=f.version
    WHERE f.available=1 AND (gc.mime IS NOT NULL OR fc.file_id IS NOT NULL)";

const ESQUEMA: &str = "
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('admin', 'reader')),
    enabled INTEGER NOT NULL DEFAULT 1,
    catalog_access INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS one_admin ON users(role) WHERE role = 'admin';
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_by_user ON sessions(user_id);
CREATE TABLE IF NOT EXISTS issues (
    id INTEGER PRIMARY KEY,
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    title TEXT NOT NULL,
    series TEXT NOT NULL,
    saga TEXT NOT NULL DEFAULT '',
    number TEXT NOT NULL,
    description TEXT NOT NULL,
    cover_date TEXT,
    source_url TEXT NOT NULL,
    cover_url TEXT,
    gcd_id INTEGER,
    attribution TEXT NOT NULL DEFAULT '[]',
    needs_review INTEGER NOT NULL DEFAULT 0,
    UNIQUE(provider, external_id)
);
CREATE TABLE IF NOT EXISTS drive_files (
    id INTEGER PRIMARY KEY,
    drive_id TEXT NOT NULL UNIQUE,
    filename TEXT NOT NULL,
    folder TEXT NOT NULL,
    format TEXT NOT NULL,
    size INTEGER,
    version TEXT NOT NULL,
    external_url TEXT NOT NULL,
    available INTEGER NOT NULL DEFAULT 1,
    issue_id INTEGER REFERENCES issues(id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS files_by_issue ON drive_files(issue_id, available, id);
CREATE TABLE IF NOT EXISTS file_content_keys (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    content_key TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS progress (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    page INTEGER NOT NULL CHECK(page >= 1),
    total INTEGER NOT NULL CHECK(total >= page),
    mode TEXT NOT NULL CHECK(mode IN ('single', 'spread')),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (user_id, issue_id)
);
CREATE TABLE IF NOT EXISTS favorites (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, issue_id)
);
CREATE TABLE IF NOT EXISTS lists (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    UNIQUE (user_id, name)
);
CREATE TABLE IF NOT EXISTS list_items (
    list_id INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
    issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    PRIMARY KEY (list_id, issue_id)
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS file_progress (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES drive_files(id) ON DELETE CASCADE,
    page INTEGER NOT NULL CHECK(page >= 1),
    total INTEGER NOT NULL CHECK(total >= page),
    mode TEXT NOT NULL CHECK(mode IN ('single', 'spread')),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (user_id, file_id)
);
CREATE TABLE IF NOT EXISTS file_progress_visibility (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES drive_files(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK(revision > 0),
    dismissed INTEGER NOT NULL CHECK(dismissed IN (0, 1)),
    PRIMARY KEY (user_id, file_id)
);
CREATE TABLE IF NOT EXISTS file_favorites (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES drive_files(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, file_id)
);
CREATE TABLE IF NOT EXISTS file_list_items (
    list_id INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES drive_files(id) ON DELETE CASCADE,
    PRIMARY KEY (list_id, file_id)
);
CREATE TABLE IF NOT EXISTS file_metadata_skips (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS file_release_matches (
    file_id INTEGER PRIMARY KEY REFERENCES drive_files(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    gcd_id INTEGER NOT NULL
);
";

const MIGRAR_LEITURA: &str = "
CREATE TEMP TABLE mapa_edicoes AS
SELECT i.id AS issue_id,
       (SELECT f.id FROM drive_files f WHERE f.issue_id=i.id
        ORDER BY f.available DESC, f.format NOT IN ('pdf','cbz','cbr'), f.id LIMIT 1) AS file_id
FROM issues i;
INSERT OR IGNORE INTO file_progress
SELECT p.user_id,m.file_id,p.page,p.total,p.mode,p.updated_at
FROM progress p JOIN mapa_edicoes m USING(issue_id) WHERE m.file_id IS NOT NULL;
INSERT OR IGNORE INTO file_favorites
SELECT v.user_id,m.file_id FROM favorites v JOIN mapa_edicoes m USING(issue_id)
WHERE m.file_id IS NOT NULL;
INSERT OR IGNORE INTO file_list_items
SELECT l.list_id,m.file_id FROM list_items l JOIN mapa_edicoes m USING(issue_id)
WHERE m.file_id IS NOT NULL ORDER BY l.rowid;
DROP TABLE mapa_edicoes;
";

fn usuario(linha: &rusqlite::Row<'_>) -> rusqlite::Result<Usuario> {
    Ok(Usuario {
        id: linha.get(0)?,
        username: linha.get(1)?,
        role: linha.get(2)?,
        enabled: linha.get(3)?,
        catalog_access: linha.get(4)?,
    })
}

impl Banco {
    pub fn abrir(caminho: &Path) -> rusqlite::Result<Self> {
        let mut conexao = Connection::open(caminho)?;
        conexao.busy_timeout(Duration::from_secs(5))?;
        conexao.pragma_update(None, "journal_mode", "WAL")?;
        conexao.execute_batch(ESQUEMA)?;
        conexao.execute_batch(include_str!("capas.sql"))?;
        let tx = conexao.transaction()?;
        if tx.execute(
            "INSERT OR IGNORE INTO settings VALUES('leitura_por_arquivo_v1','1')",
            [],
        )? > 0
        {
            tx.execute_batch(MIGRAR_LEITURA)?;
        }
        tx.commit()?;
        Ok(Self(Arc::new(Mutex::new(conexao))))
    }

    fn conexao(&self) -> Resultado<MutexGuard<'_, Connection>> {
        self.0.lock().map_err(|_| Erro::interno())
    }

    pub fn admin_existe(&self) -> Resultado<bool> {
        Ok(self.conexao()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin')",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn criar_usuario(
        &self,
        nome: &str,
        hash: &str,
        funcao: &str,
        acesso: bool,
    ) -> Resultado<Usuario> {
        let conexao = self.conexao()?;
        let inseriu = conexao.execute(
            "INSERT INTO users (username,password_hash,role,catalog_access) VALUES (?1,?2,?3,?4) ON CONFLICT DO NOTHING",
            params![nome, hash, funcao, acesso],
        )?;
        if inseriu == 0 {
            return Err(Erro::novo(
                StatusCode::CONFLICT,
                "Já existe uma conta com esse nome ou função.",
            ));
        }
        let id = conexao.last_insert_rowid();
        Ok(Usuario {
            id,
            username: nome.into(),
            role: funcao.into(),
            enabled: true,
            catalog_access: acesso,
        })
    }

    pub fn credencial(&self, nome: &str) -> Resultado<Option<(Usuario, String)>> {
        Ok(self.conexao()?.query_row(
            "SELECT id,username,role,enabled,catalog_access,password_hash FROM users WHERE username=?1 AND enabled=1",
            [nome], |r| Ok((usuario(r)?, r.get(5)?)),
        ).optional()?)
    }

    pub fn criar_sessao(&self, chave: &str, usuario_id: i64, segundos: i64) -> Resultado<()> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        tx.execute("DELETE FROM sessions WHERE expires_at<=unixepoch()", [])?;
        let criadas = tx.execute(
            "INSERT INTO sessions(id,user_id,expires_at) SELECT ?1,id,unixepoch()+?3 FROM users WHERE id=?2 AND enabled=1",
            params![chave, usuario_id, segundos],
        )?;
        if criadas == 0 {
            return Err(Erro::login());
        }
        Ok(tx.commit()?)
    }

    pub fn sessao(&self, chave: &str) -> Resultado<Option<Usuario>> {
        Ok(self
            .conexao()?
            .query_row(
                "SELECT u.id,u.username,u.role,u.enabled,u.catalog_access FROM sessions s
             JOIN users u ON u.id=s.user_id
             WHERE s.id=?1 AND s.expires_at>unixepoch() AND u.enabled=1",
                [chave],
                usuario,
            )
            .optional()?)
    }

    pub fn sair(&self, chave: &str) -> Resultado<()> {
        self.conexao()?
            .execute("DELETE FROM sessions WHERE id=?1", [chave])?;
        Ok(())
    }

    pub fn usuarios(&self) -> Resultado<Vec<Usuario>> {
        let conexao = self.conexao()?;
        let mut stmt = conexao
            .prepare("SELECT id,username,role,enabled,catalog_access FROM users ORDER BY id")?;
        Ok(stmt
            .query_map([], usuario)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn editar_leitor(&self, id: i64, habilitado: bool, acesso: bool) -> Resultado<()> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        let alteradas = tx.execute(
            "UPDATE users SET enabled=?2,catalog_access=?3 WHERE id=?1 AND role='reader'",
            params![id, habilitado, acesso],
        )?;
        if alteradas == 0 {
            return Err(Erro::ausente("Conta de leitor não encontrada."));
        }
        if !habilitado {
            tx.execute("DELETE FROM sessions WHERE user_id=?1", [id])?;
        }
        Ok(tx.commit()?)
    }

    pub fn trocar_arquivos(&self, arquivos: Vec<ItemDrive>) -> Resultado<String> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE drive_files SET available=0 WHERE available=1", [])?;
        {
            let mut inserir = tx.prepare(
                "INSERT INTO drive_files (drive_id,filename,folder,format,size,version,external_url,available)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,1)
                 ON CONFLICT(drive_id) DO UPDATE SET filename=excluded.filename,folder=excluded.folder,
                    format=excluded.format,size=excluded.size,version=excluded.version,
                    external_url=excluded.external_url,available=1 RETURNING id"
            )?;
            let mut ler_chave =
                tx.prepare("SELECT version, content_key FROM file_content_keys WHERE file_id=?1")?;
            let mut guardar_chave = tx.prepare("INSERT INTO file_content_keys VALUES (?1,?2,?3)
                ON CONFLICT(file_id) DO UPDATE SET version=excluded.version,content_key=excluded.content_key")?;
            let mut reaproveitar_capa =
                tx.prepare("UPDATE file_covers SET version=?3 WHERE file_id=?1 AND version=?2")?;
            let mut reaproveitar_ficha = tx.prepare(
                "UPDATE file_release_matches SET version=?3 WHERE file_id=?1 AND version=?2",
            )?;
            for item in arquivos {
                let versao = crate::auth::hash_token(&format!("{}:{}", item.id, item.versao));
                let id: i64 = inserir.query_row(
                    params![
                        item.id,
                        item.nome,
                        item.pasta,
                        item.formato,
                        item.tamanho,
                        versao,
                        item.url
                    ],
                    |linha| linha.get(0),
                )?;
                if let Some(chave) = item.chave_conteudo {
                    let anterior: Option<(String, String)> = ler_chave
                        .query_row([id], |linha| Ok((linha.get(0)?, linha.get(1)?)))
                        .optional()?;
                    if let Some((versao_anterior, chave_anterior)) = anterior
                        && chave_anterior == chave
                        && versao_anterior != versao
                    {
                        reaproveitar_capa.execute(params![id, versao_anterior, versao])?;
                        reaproveitar_ficha.execute(params![id, versao_anterior, versao])?;
                    }
                    guardar_chave.execute(params![id, versao, chave])?;
                }
            }
        }
        let data: String =
            tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                r.get(0)
            })?;
        tx.execute(
            "INSERT INTO settings(key,value) VALUES ('ultima_atualizacao',?1)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [&data],
        )?;
        tx.commit()?;
        Ok(data)
    }

    pub fn ultima_atualizacao(&self) -> Resultado<Option<String>> {
        Ok(self
            .conexao()?
            .query_row(
                "SELECT value FROM settings WHERE key='ultima_atualizacao'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn arquivos_disponiveis(&self) -> Resultado<u64> {
        Ok(self.conexao()?.query_row(
            "SELECT count(*) FROM drive_files WHERE available=1",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn arquivos(&self, termo: &str, pagina: u32, estado: &str) -> Resultado<(u64, Vec<Value>)> {
        const POR_PAGINA: u32 = 40;
        let conexao = self.conexao()?;
        let filtro = "WHERE (?1='' OR instr(lower(f.filename||' '||f.folder||' '||coalesce(i.title,'')),lower(?1))>0)
                            AND (?4='' OR (?4='unlinked' AND f.issue_id IS NULL) OR (?4='linked' AND f.issue_id IS NOT NULL))";
        let origem = "FROM drive_files f LEFT JOIN issues i ON i.id=f.issue_id";
        let contagem = format!("SELECT count(*) {origem} {filtro}");
        let total = conexao.query_row(&contagem, params![termo, 0, 0, estado], |r| r.get(0))?;
        let consulta = format!("SELECT f.id,f.filename,f.folder,f.format,f.size,f.available,f.issue_id,i.title,
                i.series,i.number,i.cover_date,i.id,i.provider,i.external_id,i.description,i.saga,i.needs_review,f.external_url {origem} {filtro}
                ORDER BY f.available DESC, f.issue_id IS NOT NULL, f.folder COLLATE NOCASE,f.filename COLLATE NOCASE,f.id
                LIMIT ?2 OFFSET ?3");
        let mut stmt = conexao.prepare(&consulta)?;
        let offset = u64::from(pagina - 1) * u64::from(POR_PAGINA);
        let arquivos = stmt
            .query_map(params![termo, POR_PAGINA, offset, estado], |r| {
                Ok(json!({
                    "id": r.get::<_,i64>(0)?,
                    "filename": r.get::<_,String>(1)?,
                    "folder": r.get::<_,String>(2)?,
                    "format": r.get::<_,String>(3)?,
                    "size": r.get::<_,Option<i64>>(4)?,
                    "available": r.get::<_,bool>(5)?,
                    "issue_id": r.get::<_,Option<i64>>(6)?,
                    "issue_title": r.get::<_,Option<String>>(7)?,
                    "issue_series": r.get::<_,Option<String>>(8)?,
                    "issue_number": r.get::<_,Option<String>>(9)?,
                    "cover_date": r.get::<_,Option<String>>(10)?,
                    "provider": r.get::<_,Option<String>>(12)?,
                    "external_id": r.get::<_,Option<String>>(13)?,
                    "description": r.get::<_,Option<String>>(14)?,
                    "saga": r.get::<_,Option<String>>(15)?,
                    "needs_review": r.get::<_,Option<bool>>(16)?,
                    "source_url": r.get::<_,String>(17)?
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((total, arquivos))
    }

    pub fn vincular(&self, arquivo: i64, edicao: &EdicaoExterna, saga: &str) -> Resultado<i64> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        let id = Self::gravar_edicao(&tx, edicao, saga)?;
        if tx.execute(
            "UPDATE drive_files SET issue_id=?2 WHERE id=?1 AND available=1",
            params![arquivo, id],
        )? == 0
        {
            return Err(Erro::ausente(
                "Arquivo não encontrado no índice atual do Drive.",
            ));
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn arquivos_sem_metadados(&self) -> Resultado<Vec<(i64, String, String, String)>> {
        let conexao = self.conexao()?;
        let mut stmt = conexao.prepare(
            "SELECT f.id,f.filename,f.folder,f.format FROM drive_files f
             WHERE f.available=1 AND f.issue_id IS NULL AND f.format IN ('pdf','cbz','cbr')
             AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)",
        )?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn aplicar_metadados_locais(&self, vinculos: &[(i64, EdicaoExterna)]) -> Resultado<usize> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        let mut aplicados = 0;
        for (arquivo, edicao) in vinculos {
            let pode_aplicar: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM drive_files f WHERE id=?1 AND available=1 AND issue_id IS NULL
                 AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id))",
                [arquivo],
                |r| r.get(0),
            )?;
            if pode_aplicar {
                let id = Self::gravar_edicao(&tx, edicao, "")?;
                aplicados += tx.execute(
                    "UPDATE drive_files SET issue_id=?2 WHERE id=?1",
                    params![arquivo, id],
                )?;
            }
        }
        tx.commit()?;
        Ok(aplicados)
    }

    fn gravar_edicao(conexao: &Connection, edicao: &EdicaoExterna, saga: &str) -> Resultado<i64> {
        let atribuicao = serde_json::to_value(edicao)
            .map_err(|_| Erro::interno())?
            .get("attribution")
            .cloned()
            .unwrap_or(json!([]))
            .to_string();
        Ok(conexao.query_row(
            "INSERT INTO issues(provider,external_id,title,series,saga,number,description,cover_date,source_url,cover_url,gcd_id,attribution)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(provider,external_id) DO UPDATE SET
                title=excluded.title,series=excluded.series,number=excluded.number,
                saga=CASE WHEN excluded.saga<>'' THEN excluded.saga ELSE issues.saga END,
                description=excluded.description,cover_date=excluded.cover_date,source_url=excluded.source_url,
                cover_url=excluded.cover_url,gcd_id=excluded.gcd_id,attribution=excluded.attribution
             RETURNING id",
            params![edicao.provider,edicao.external_id,edicao.title,edicao.series,saga,edicao.number,
                edicao.description,edicao.cover_date,edicao.source_url,edicao.cover_url,edicao.gcd_id,atribuicao],
            |r| r.get(0),
        )?)
    }

    pub fn desvincular(&self, arquivo: i64) -> Resultado<()> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        if tx.execute(
            "UPDATE drive_files SET issue_id=NULL WHERE id=?1",
            [arquivo],
        )? == 0
        {
            return Err(Erro::ausente("Arquivo não encontrado no índice do Drive."));
        }
        tx.execute(
            "INSERT OR IGNORE INTO file_metadata_skips VALUES (?1)",
            [arquivo],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn editar_edicao(&self, id: i64, saga: &str, revisar: bool) -> Resultado<()> {
        if self.conexao()?.execute(
            "UPDATE issues SET saga=?2,needs_review=?3 WHERE id=?1",
            params![id, saga, revisar],
        )? == 0
        {
            return Err(Erro::ausente("Edição não encontrada."));
        }
        Ok(())
    }

    pub fn catalogo(&self, usuario_id: i64) -> Resultado<Vec<Value>> {
        let conexao = self.conexao()?;
        let mut stmt = conexao.prepare(
            "SELECT f.id,i.title,NULLIF(i.series,''),i.saga,i.number,i.description,i.cover_date,i.provider,i.source_url,
                    i.cover_url IS NOT NULL,i.gcd_id,f.format,f.size,f.external_url,f.version,i.needs_review,
                    p.page,p.total,p.mode,p.updated_at,EXISTS(SELECT 1 FROM file_favorites v WHERE v.file_id=f.id AND v.user_id=?1),
                    i.attribution,i.id,f.filename,f.folder,CASE WHEN gc.mime IS NOT NULL THEN gc.gcd_id END,
                    fc.page,COALESCE(pv.revision,0),COALESCE(pv.dismissed,0),
                    COALESCE(fr.gcd_id,i.gcd_id,cm.gcd_id)
             FROM drive_files f
             LEFT JOIN issues i ON i.id=f.issue_id
             LEFT JOIN gcd_cover_matches cm ON cm.file_id=f.id
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             LEFT JOIN gcd_covers gc ON gc.gcd_id=COALESCE(i.gcd_id,cm.gcd_id)
             LEFT JOIN file_covers fc ON fc.file_id=f.id AND fc.version=f.version
             LEFT JOIN file_release_matches fr ON fr.file_id=f.id AND fr.version=f.version
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             LEFT JOIN file_progress p ON p.file_id=f.id AND p.user_id=?1
             LEFT JOIN file_progress_visibility pv ON pv.file_id=f.id AND pv.user_id=?1
             WHERE f.available=1
             ORDER BY i.cover_date DESC NULLS LAST,f.folder COLLATE NOCASE,f.filename COLLATE NOCASE,f.id",
        )?;
        Ok(stmt.query_map([usuario_id], |r| {
            let id: i64 = r.get(0)?;
            let data: Option<String> = r.get(6)?;
            let ano = data.as_deref().and_then(|d| d.get(..4)).and_then(|p| p.parse::<u32>().ok());
            let formato: String = r.get(11)?;
            let progresso = match r.get::<_, Option<u32>>(16)? {
                Some(pagina) => {
                    let total: u32 = r.get(17)?;
                    let modo: String = r.get(18)?;
                    let concluido = pagina >= total || (modo == "spread" && total % 2 == 0 && pagina == total - 1);
                    json!({"page":pagina,"total":total,"mode":modo,"updated_at":r.get::<_,String>(19)?,
                        "completed":concluido,"dismissed":r.get::<_,bool>(28)?})
                }
                None => Value::Null,
            };
            let atribuicao: Option<String> = r.get(21)?;
            let editorial: Option<i64> = r.get(22)?;
            let tem_capa: bool = r.get(9)?;
            let arquivo: String = r.get(23)?;
            let pasta: String = r.get(24)?;
            let url_arquivo: String = r.get(13)?;
            let capa_local: Option<i64> = r.get(25)?;
            let pagina_capa: Option<u32> = r.get(26)?;
            let capa_do_arquivo = capa_local.is_none() && !tem_capa && pagina_capa.is_some();
            let rotulos = crate::nomes::rotulos(
                &arquivo,
                &pasta,
                r.get::<_,Option<String>>(1)?.as_deref(),
                r.get::<_,Option<String>>(2)?.as_deref(),
                r.get::<_,Option<String>>(3)?.as_deref(),
                r.get::<_,Option<String>>(4)?.as_deref(),
            );
            Ok(json!({
                "id":id,"editorial_id":editorial,"filename":arquivo,"folder":pasta,
                "title":rotulos.titulo,"series":rotulos.serie,"saga":rotulos.saga,"number":rotulos.numero,
                "description":r.get::<_,Option<String>>(5)?.unwrap_or_default(),
                "cover_date":data,"year":ano,"metadata_source":r.get::<_,Option<String>>(7)?,"metadata_url":r.get::<_,Option<String>>(8)?,
                "release_gcd_id":r.get::<_,Option<u64>>(29)?,"release_number":r.get::<_,Option<String>>(3)?,
                "cover_url":if capa_local.is_some() || capa_do_arquivo { Some(format!("/api/files/{id}/cover")) }
                    else { editorial.filter(|_| tem_capa).map(|id|format!("/api/issues/{id}/cover")) },
                "cover_source_url":capa_local.map(|g|format!("https://www.comics.org/issue/{g}/"))
                    .or_else(|| capa_do_arquivo.then(|| url_arquivo.clone())),
                "cover_from_file":capa_do_arquivo,
                "gcd_url":r.get::<_,Option<u64>>(10)?.map(|g|format!("https://www.comics.org/issue/{g}/")),
                "format":formato,"size":r.get::<_,Option<i64>>(12)?,"source_url":url_arquivo,
                "version":r.get::<_,String>(14)?,"needs_review":r.get::<_,Option<bool>>(15)?.unwrap_or(false),"progress":progresso,
                "progress_revision":r.get::<_,u32>(27)?,
                "readable":matches!(formato.as_str(),"pdf"|"cbz"|"cbr"),"favorite":r.get::<_,bool>(20)?,
                "attribution":atribuicao.and_then(|valor| serde_json::from_str::<Value>(&valor).ok()).unwrap_or(json!([]))
            }))
        })?.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn id_arquivo_edicao(&self, id: i64) -> Resultado<i64> {
        self.conexao()?
            .query_row(
                "SELECT id FROM drive_files WHERE issue_id=?1 AND available=1
                 ORDER BY format NOT IN ('pdf','cbz','cbr'),id LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição indisponível no Drive."))
    }

    pub fn arquivo_leitura(&self, id: i64) -> Resultado<ArquivoLeitura> {
        self.conexao()?
            .query_row(
                "SELECT drive_id,format,version FROM drive_files WHERE id=?1 AND available=1",
                [id],
                |r| {
                    Ok(ArquivoLeitura {
                        drive_id: r.get(0)?,
                        formato: r.get(1)?,
                        versao: r.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição indisponível no Drive."))
    }

    pub fn referencia_gcd(&self, id: i64) -> Resultado<Option<u64>> {
        Ok(self
            .conexao()?
            .query_row(
                "SELECT COALESCE(fr.gcd_id,i.gcd_id,cm.gcd_id) FROM drive_files f
             LEFT JOIN issues i ON i.id=f.issue_id
             LEFT JOIN gcd_cover_matches cm ON cm.file_id=f.id
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             LEFT JOIN file_release_matches fr ON fr.file_id=f.id AND fr.version=f.version
                AND NOT EXISTS (SELECT 1 FROM file_metadata_skips s WHERE s.file_id=f.id)
             WHERE f.id=?1 AND f.available=1",
                [id],
                |linha| linha.get(0),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição indisponível no acervo."))?)
    }

    pub fn marcar_preparo(&self, id: i64) -> Resultado<()> {
        self.conexao()?
            .execute("UPDATE issues SET needs_review=1 WHERE id=(SELECT issue_id FROM drive_files WHERE id=?1)", [id])?;
        Ok(())
    }

    pub fn capa_arquivo(&self, id: i64) -> Resultado<(String, Vec<u8>)> {
        self.conexao()?
            .query_row(&format!("{SELECAO_CAPAS} AND f.id=?1"), [id], |r| {
                Ok((r.get(1)?, r.get(2)?))
            })
            .optional()?
            .ok_or_else(|| Erro::ausente("Sem capa disponível na fonte de catálogo."))
    }

    pub fn capas_arquivos(&self, ids: &[i64]) -> Resultado<Vec<CapaArquivo>> {
        let filtros = vec!["?"; ids.len()].join(",");
        let conexao = self.conexao()?;
        let mut stmt = conexao.prepare(&format!("{SELECAO_CAPAS} AND f.id IN ({filtros})"))?;
        Ok(stmt
            .query_map(params_from_iter(ids), |linha| {
                Ok(CapaArquivo {
                    id: linha.get(0)?,
                    mime: linha.get(1)?,
                    imagem: linha.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn capa(&self, id: i64) -> Resultado<String> {
        self.conexao()?
            .query_row(
                "SELECT cover_url FROM issues WHERE id=?1 AND cover_url IS NOT NULL
             AND EXISTS(SELECT 1 FROM drive_files f WHERE f.issue_id=issues.id AND f.available=1)",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Sem capa disponível na fonte de catálogo."))
    }

    pub fn metadados_edicao(&self, id: i64) -> Resultado<(String, String)> {
        self.conexao()?
            .query_row(
                "SELECT provider,external_id FROM issues WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição não encontrada."))
    }

    pub fn progresso(
        &self,
        usuario_id: i64,
        edicao: i64,
        pagina: u32,
        total: u32,
        modo: &str,
        revisao: u32,
    ) -> Resultado<()> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revisao_atual, pagina_anterior, oculto): (u32, u32, bool) = tx
            .query_row(
                "SELECT COALESCE(pv.revision,0),COALESCE(p.page,1),COALESCE(pv.dismissed,0)
                 FROM drive_files f
                 LEFT JOIN file_progress p ON p.file_id=f.id AND p.user_id=?1
                 LEFT JOIN file_progress_visibility pv ON pv.file_id=f.id AND pv.user_id=?1
                 WHERE f.id=?2 AND f.available=1",
                params![usuario_id, edicao],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição indisponível no Drive."))?;
        if revisao != revisao_atual {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO file_progress VALUES (?1,?2,?3,?4,?5,strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(user_id,file_id) DO UPDATE SET
                page=excluded.page,total=excluded.total,mode=excluded.mode,updated_at=excluded.updated_at",
            params![usuario_id,edicao,pagina,total,modo],
        )?;
        if oculto && pagina != pagina_anterior {
            tx.execute(
                "UPDATE file_progress_visibility SET dismissed=0 WHERE user_id=?1 AND file_id=?2",
                params![usuario_id, edicao],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn ocultar_progresso(&self, usuario_id: i64, edicao: i64) -> Resultado<u32> {
        self.conexao()?
            .query_row(
                "INSERT INTO file_progress_visibility(user_id,file_id,revision,dismissed)
                 SELECT ?1,id,1,1 FROM drive_files WHERE id=?2 AND available=1
                 ON CONFLICT(user_id,file_id) DO UPDATE SET
                    revision=revision+(dismissed=0),dismissed=1
                 RETURNING revision",
                params![usuario_id, edicao],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Edição indisponível no Drive."))
    }

    pub fn favorito(&self, usuario_id: i64, edicao: i64, favoritar: bool) -> Resultado<()> {
        self.arquivo_leitura(edicao)?;
        let comando = if favoritar {
            "INSERT INTO file_favorites VALUES (?1,?2) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM file_favorites WHERE user_id=?1 AND file_id=?2"
        };
        self.conexao()?
            .execute(comando, params![usuario_id, edicao])?;
        Ok(())
    }

    pub fn listas(&self, usuario_id: i64) -> Resultado<Vec<Value>> {
        let conexao = self.conexao()?;
        let mut stmt = conexao.prepare("SELECT id,name FROM lists WHERE user_id=?1 ORDER BY id")?;
        let listas = stmt
            .query_map([usuario_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut itens = conexao
            .prepare("SELECT file_id FROM file_list_items WHERE list_id=?1 ORDER BY rowid")?;
        listas
            .into_iter()
            .map(|(id, nome)| {
                let ids = itens
                    .query_map([id], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(json!({"id":id,"name":nome,"file_ids":ids}))
            })
            .collect()
    }

    pub fn criar_lista(&self, usuario_id: i64, nome: &str) -> Resultado<Value> {
        let conexao = self.conexao()?;
        if conexao.execute(
            "INSERT INTO lists (user_id,name) VALUES (?1,?2) ON CONFLICT DO NOTHING",
            params![usuario_id, nome],
        )? == 0
        {
            return Err(Erro::novo(
                StatusCode::CONFLICT,
                "Você já tem uma lista com esse nome.",
            ));
        }
        Ok(json!({"id":conexao.last_insert_rowid(),"name":nome,"file_ids":[]}))
    }

    pub fn excluir_lista(&self, usuario_id: i64, lista: i64) -> Resultado<()> {
        if self.conexao()?.execute(
            "DELETE FROM lists WHERE id=?1 AND user_id=?2",
            params![lista, usuario_id],
        )? == 0
        {
            return Err(Erro::ausente("Lista não encontrada."));
        }
        Ok(())
    }

    pub fn exportar_lista(&self, usuario: i64, lista: i64) -> Resultado<(String, Vec<String>)> {
        let conexao = self.conexao()?;
        let nome = conexao
            .query_row(
                "SELECT name FROM lists WHERE id=?1 AND user_id=?2",
                params![lista, usuario],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Erro::ausente("Lista não encontrada."))?;
        let mut itens = conexao.prepare(
            "SELECT f.drive_id FROM file_list_items l JOIN drive_files f ON f.id=l.file_id
             WHERE l.list_id=?1 ORDER BY l.rowid",
        )?;
        let ids = itens
            .query_map([lista], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((nome, ids))
    }

    pub fn importar_lista(&self, usuario: i64, nome: &str, itens: &[String]) -> Resultado<Value> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut ids = Vec::new();
        {
            let mut arquivo =
                tx.prepare("SELECT id FROM drive_files WHERE drive_id=?1 AND available=1")?;
            for referencia in itens {
                if let Some(id) = arquivo
                    .query_row([referencia], |r| r.get::<_, i64>(0))
                    .optional()?
                {
                    ids.push(id);
                }
            }
        }
        if !itens.is_empty() && ids.is_empty() {
            return Err(Erro::ausente(
                "Nenhuma edição desta lista foi encontrada no acervo.",
            ));
        }
        let mut titulo = nome.to_owned();
        let mut copia = 2;
        while tx.execute(
            "INSERT INTO lists (user_id,name) VALUES (?1,?2) ON CONFLICT DO NOTHING",
            params![usuario, titulo],
        )? == 0
        {
            let sufixo = format!(" ({copia})");
            let limite = 100 - sufixo.len();
            let fim = nome.floor_char_boundary(limite.min(nome.len()));
            titulo = format!("{}{sufixo}", nome[..fim].trim_end());
            copia += 1;
        }
        let lista = tx.last_insert_rowid();
        {
            let mut adicionar = tx.prepare("INSERT INTO file_list_items VALUES (?1,?2)")?;
            for id in &ids {
                adicionar.execute(params![lista, id])?;
            }
        }
        tx.commit()?;
        Ok(json!({"id":lista,"name":titulo,"file_ids":ids,"missing":itens.len() - ids.len()}))
    }

    pub fn lista_edicao(
        &self,
        usuario_id: i64,
        lista: i64,
        edicao: i64,
        incluir: bool,
    ) -> Resultado<()> {
        let mut conexao = self.conexao()?;
        let tx = conexao.transaction()?;
        let propria: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM lists WHERE id=?1 AND user_id=?2)",
            params![lista, usuario_id],
            |r| r.get(0),
        )?;
        if !propria {
            return Err(Erro::ausente("Lista não encontrada."));
        }
        if incluir {
            let disponivel: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM drive_files WHERE id=?1 AND available=1)",
                [edicao],
                |r| r.get(0),
            )?;
            if !disponivel {
                return Err(Erro::ausente("Edição indisponível."));
            }
            tx.execute(
                "INSERT INTO file_list_items VALUES (?1,?2) ON CONFLICT DO NOTHING",
                params![lista, edicao],
            )?;
        } else {
            tx.execute(
                "DELETE FROM file_list_items WHERE list_id=?1 AND file_id=?2",
                params![lista, edicao],
            )?;
        }
        Ok(tx.commit()?)
    }
}
