<p align="center">
  <img src="static/assets/aurus-ui-brand.png" width="80" height="80" alt="Livro dourado com estrela roxa, ícone do Aurus Comic">
</p>

<h1 align="center">Aurus Comic</h1>

<p align="center">
  Uma estante digital para organizar e ler quadrinhos no PC e no celular.
</p>

<p align="center">
  <a href="#telas-do-aurus"><strong>Ver as telas</strong></a>
  · <a href="#primeiros-passos">Primeiros passos</a>
  · <a href="docs/GUIA.md">Guia de uso</a>
  · <a href="docs/DESENVOLVIMENTO.md">Guia técnico</a>
</p>

## Home

Volte ao capítulo que estava lendo, abra uma edição em destaque ou percorra as prateleiras da biblioteca.

![Home do Aurus Comic com Little Nemo em destaque, botões de leitura e favoritos e a prateleira Continuar lendo](docs/imagens/home.webp)

O Aurus Comic roda no Windows e abre no navegador. Ele indexa as pastas do seu Google Drive, organiza as edições em uma biblioteca e abre PDFs, CBZs e CBRs no leitor. Favoritos, listas e progresso são guardados no SQLite da instalação.

## Telas do Aurus

### Coleções

Explore as pastas do acervo como coleções com capa. Abra um grupo para ver as edições que o compõem, ou navegue por personagens, sagas e seleções de leitura.

![Coleções do Drive com busca e cartões ilustrados de Krazy Kat, Little Nemo e The Yellow Kid](docs/imagens/colecoes.webp)

### Minha lista

Monte uma sequência de leitura na ordem em que adicionar as edições. Na própria lista, exporte para JSON e importe em outra instalação do Aurus com acesso ao mesmo acervo.

![Minha Estante com a lista Domingos em quadrinhos, seis edições na ordem escolhida e os botões de importação e exportação JSON](docs/imagens/minha-lista.webp)

### Catálogo

Navegue pela grade de edições, filtre por série e abra a ficha de uma HQ. Metadados de fontes como Grand Comics Database e Metron podem complementar datas, créditos e sinopses.

![Catálogo de edições com filtro por série, capas de tiras históricas e identificação de cada edição](docs/imagens/catalogo.webp)

### Leitor

Leia em rolagem vertical ou com duas páginas lado a lado. Ajuste o zoom, vá direto a uma página pela barra inferior e avance ou volte entre capítulos quando houver outra edição na sequência.

![Leitor do Aurus Comic em páginas duplas com duas pranchas de Little Nemo e a barra de navegação na parte inferior](docs/imagens/leitor.webp)

*As capturas usam uma instalação de demonstração com tiras históricas em domínio público.* [Little Nemo, de Winsor McCay](https://commons.wikimedia.org/wiki/Category:Little_Nemo_in_Slumberland,_1905) · [Krazy Kat, de George Herriman](https://commons.wikimedia.org/wiki/File:Krazy_Kat_1916-04-30.jpg) · [The Yellow Kid, de Richard F. Outcault](https://commons.wikimedia.org/wiki/File:1896-11-08_Yellow_Kid.jpg)

## Primeiros passos

1. Instale o Rust 1.95 ou posterior, clone o repositório e cadastre a conta que vai administrar a instalação.

   ```powershell
   git clone https://github.com/samvieiracar-debug/Aurus-Comic.git
   Set-Location Aurus-Comic
   cargo run --locked -- init-admin
   ```

2. Crie `dados/pastas-drive.txt` e coloque um ID por linha. Use o trecho que aparece depois de `/folders/` no endereço de cada pasta do seu Drive.
3. Execute `cargo run --locked -- servir` e abra [a estante local](http://127.0.0.1:4317). Para pastas públicas, crie uma chave da Google Drive API e use **Configurações → Arquivos e catálogo → Google Drive**. Para pastas privadas, autorize o acesso por OAuth. [Passo a passo do Google Drive](docs/GUIA.md#conectar-o-google-drive)
4. Acompanhe a importação nas configurações. Quando as edições aparecerem, abra uma capa na home ou use o filtro em **Edições** para encontrar a série que quer ler.

## Acesso pelo celular

Com a estante aberta no PC, configure um endereço HTTPS e entre em **Configurações → Conexão**. Escaneie o QR com a câmera do celular ou copie o endereço. Em **Contas**, o administrador pode dar a outro leitor acesso ao catálogo. [Como configurar o acesso HTTPS](docs/GUIA.md#acesso-pelo-celular)

## Como o acervo chega ao leitor

```mermaid
flowchart LR
    A["Pastas autorizadas do Google Drive"] --> B["Servidor Rust e índice SQLite"]
    C["Fontes de metadados"] --> B
    B --> D["Estante e catálogo no navegador"]
    D --> E["Leitor PDF, CBZ e CBR"]
    E --> F["Progresso de leitura"]
    F --> B
```

O banco local começa vazio. Contas, credenciais, listas pessoais, histórico e configurações ficam em `dados/`, fora do Git.

## Guias

[Configuração do Drive e OAuth](docs/GUIA.md#conectar-o-google-drive) · [Leitura e listas](docs/GUIA.md#leitura-e-listas) · [Build do executável para Windows](docs/DESENVOLVIMENTO.md#compilar-no-windows) · [Metadados e capas](docs/DESENVOLVIMENTO.md#metadados-e-capas)
