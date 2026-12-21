# Guia técnico

## Compilar no Windows

Com Rust 1.95 ou posterior instalado, execute na raiz:

```powershell
cargo fmt --check
cargo test --locked
cargo build --release --locked
```

Para abrir por duplo clique, copie `target/release/estante-hq.exe` para `executaveis/Estante HQ.exe`. A aplicação usa a pasta `static/` do projeto para servir a interface.

## Componentes

| Caminho | Responsabilidade |
| --- | --- |
| `src/acervo.rs` | Indexação do Google Drive, leitura parcial e preparação de arquivos. |
| `src/api.rs` e `src/banco.rs` | API HTTP, contas, catálogo, progresso, favoritos e listas no SQLite. |
| `src/metadados.rs` e `src/catalogo_local.rs` | Fichas de fontes externas e consultas às bases locais. |
| `static/` | Interface web, leitor e cache de páginas no navegador. |
| `scripts/` | Assistentes do Drive, obtenção de capas e importação de fichas editoriais. |

O leitor usa o PDF.js para PDF, o índice ZIP para CBZ e o `tar.exe` com libarchive para CBR. Arquivos que precisam de preparação usam armazenamento temporário. O leitor mantém o cache local separado por conta e revisão do arquivo e limpa o cache ao sair da conta.

## Configuração local

| Variável ou arquivo | Uso |
| --- | --- |
| `ESTANTEHQ_DADOS` | Diretório de dados. O padrão é `dados/`. |
| `ESTANTEHQ_PORTA` | Porta HTTP local. O padrão é `4317`. |
| `dados/pastas-drive.txt` | Um ID de pasta do Google Drive por linha. |
| `dados/origem-https.txt` ou `ESTANTEHQ_ORIGEM_HTTPS` | Origem HTTPS autorizada para acesso remoto. |

O banco `estante.sqlite3`, os logs, as credenciais e o índice ficam na pasta de dados. Os executáveis e os artefatos de compilação também ficam fora do controle de versão.

## Metadados e capas

- **GCD local.** Extraia `gcd.sqlite` da base compacta para `dados/metadados/gcd.sqlite`. Ela fornece séries, números e datas. [Extração e créditos](https://github.com/heisehis/paperbunkr-gcd-data/releases)
- **GCD completo.** Importe sinopses, créditos e datas pelos IDs editoriais confirmados. [Download do GCD](https://www.comics.org/download/)

  ```powershell
  python .\scripts\Importar-FichasGcd.py --dump-sqlite "C:\caminho\gcd.zip"
  ```

- **GCData.** Com DuckDB no Python, use `scripts/Importar-FichasGcd.py --parquet` para importar créditos dos snapshots públicos. [Snapshots do GCData](https://gcdata.org/explore/)
- **API do GCD e Metron.** Use `ESTANTEHQ_GCD_TOKEN_FILE` ou `ESTANTEHQ_METRON_TOKEN_FILE` para fornecer tokens locais. As variáveis sem o sufixo `_FILE` também são aceitas. [API do GCD](https://github.com/GrandComicsDatabase/gcd-django/wiki/API) · [API do Metron](https://github.com/Metron-Project/metron/blob/master/api/README.md)
- **Arquivos editoriais.** O administrador pode vincular metadados separados no formato ComicInfo ou MetronInfo. [ComicInfo](https://anansi-project.github.io/docs/comicinfo/documentation) · [MetronInfo](https://anansi-project.github.io/docs/metroninfo/schemas/v1.2)
- **Capas.** Use `scripts/Buscar-Capas.py` com a base GCD local. Para extrair as capas dos arquivos com acesso autorizado, instale `pypdfium2`, `rarfile`, `Pillow` e `requests` no Python e execute `scripts/Completar-Capas.py`. Se necessário, indique o executável do 7-Zip em `ESTANTEHQ_7ZIP`.
