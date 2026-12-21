<p align="center">
  <img src="static/assets/aurus-ui-brand.png" width="76" height="76" alt="Ícone do Aurus Comic">
</p>

<h1 align="center">Aurus Comic</h1>

<p align="center">
  Organize seus quadrinhos em uma estante digital, continue a leitura de onde parou e abra sua biblioteca no celular.
</p>

<p align="center">
  <a href="#primeiros-passos"><strong>Primeiros passos</strong></a>
  · <a href="docs/GUIA.md">Guia de uso</a>
  · <a href="docs/DESENVOLVIMENTO.md">Guia técnico</a>
</p>

O Aurus Comic roda no Windows e abre no navegador. O backend em Rust consulta pastas do Google Drive, o SQLite guarda o índice e o progresso, e o leitor abre PDFs, CBZs e CBRs. Cada instalação configura o próprio acervo.

## Primeiros passos

1. Instale o Rust 1.95 ou posterior e clone este repositório. Crie o primeiro administrador e inicie o servidor em um terminal.

   ```powershell
   git clone https://github.com/samvieiracar-debug/Aurus-Comic.git
   Set-Location Aurus-Comic
   cargo run --locked -- init-admin
   cargo run --locked -- servir
   ```

2. Abra [a estante local](http://127.0.0.1:4317) no navegador. Informe os IDs das pastas do seu Google Drive em `dados/pastas-drive.txt`, um por linha, e reabra o servidor.
3. Para pastas públicas, crie uma chave da **Google Drive API** e conecte-a em **Configurações → Arquivos e catálogo → Google Drive**. Para pastas privadas, configure a autorização OAuth conforme o guia. [Como conectar o Drive](docs/GUIA.md#conectar-o-google-drive)
4. Quando o catálogo estiver pronto, abra uma edição ou explore **Séries**, **Sagas** e **Coleções**. Para acessar de outro aparelho, configure o endereço HTTPS e escaneie o QR em **Configurações → Conexão**. [Acesso pelo celular](docs/GUIA.md#acesso-pelo-celular)

## O que você encontra

| Área | O que dá para fazer |
| --- | --- |
| **Estante** | Navegar por séries, sagas, personagens e coleções. As prateleiras da home dão acesso a leituras em andamento e roteiros editoriais. |
| **Leitor** | Ler em rolagem vertical ou em páginas duplas, ajustar o zoom e avançar ou voltar entre capítulos disponíveis. |
| **Minha Estante** | Guardar favoritos, retomar leituras e organizar listas na ordem em que as edições foram adicionadas. As listas podem ser importadas e exportadas em JSON. |
| **Catálogo** | Consultar fichas editoriais e complementar datas, sinopses e créditos com fontes como Grand Comics Database e Metron. |
| **Conexão** | Copiar o endereço HTTPS ou abrir a estante no celular pelo QR code. Cada leitor entra com sua própria conta. |

## Fluxo de uso

```mermaid
flowchart LR
    A["Escolha as pastas do Drive"] --> B["Conecte e atualize o acervo"]
    B --> C["Navegue pela estante"]
    C --> D["Abra uma edição"]
    D --> E["Retome a leitura ou avance de capítulo"]
    C --> F["Organize favoritos e listas"]
    C --> G["Abra no celular por HTTPS"]
```

## Tela de configuração

![Configurações do Aurus Comic em uma instalação limpa, com a conexão do Google Drive pronta para receber a chave de API](docs/imagens/configuracao.webp)

## Dados locais

O Aurus Comic começa com um banco vazio. Contas, senhas, sessões, progresso, listas pessoais, credenciais e o índice do acervo ficam na pasta local `dados/`. Use pastas cujos quadrinhos você tenha autorização para acessar.

## Continue pelo guia

[Google Drive e OAuth](docs/GUIA.md#conectar-o-google-drive) · [Leitura e listas](docs/GUIA.md#leitura-e-listas) · [Compilação e metadados](docs/DESENVOLVIMENTO.md)
