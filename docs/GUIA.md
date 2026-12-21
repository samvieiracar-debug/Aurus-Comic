# Guia de uso

## Abrir a estante

Siga os [primeiros passos](../README.md#primeiros-passos) para cadastrar seu administrador. A porta padrão é **4317**. Pressione **Ctrl+C** no terminal do servidor para encerrar a aplicação.

## Conectar o Google Drive

Crie `dados/pastas-drive.txt` dentro do projeto. Para cada pasta, copie o ID que aparece depois de `/folders/` no link do Google Drive e cole-o em sua própria linha. A estante percorre as subpastas. Reabra o servidor ao alterar a seleção de pastas.

### Chave de API para pastas públicas

1. No [Google Cloud Console](https://console.cloud.google.com/), crie ou selecione um projeto.
2. Abra a [página da Google Drive API](https://console.cloud.google.com/apis/library/drive.googleapis.com) e clique em **Ativar**.
3. Em **APIs e serviços → Credenciais**, escolha **Criar credenciais → Chave de API**.
4. Edite a chave, escolha **Restringir chave** e selecione **Google Drive API** nas restrições de API.
5. Entre na estante como administrador. Abra **Configurações → Arquivos e catálogo → Google Drive**, cole a chave em **Conectar por chave de API** e clique em **Validar e conectar**.

A estante grava a chave localmente em `dados/credenciais/drive-api-key.txt` e inicia a importação. Acompanhe o andamento na mesma tela. Também é possível usar o script `scripts/Configurar-Chave-Drive.ps1` ou as variáveis `ESTANTEHQ_DRIVE_API_KEY_FILE` e `ESTANTEHQ_DRIVE_API_KEY`. As variáveis de ambiente têm prioridade sobre a configuração feita pelo navegador.

![Painel de configuração do Google Drive com o campo de chave de API vazio e o botão Validar e conectar](imagens/configuracao.webp)

### OAuth para pastas privadas

1. Ative a **Google Drive API** no projeto do Google Cloud.
2. Em **Google Auth Platform**, crie um cliente OAuth do tipo **Aplicativo para computador**. Se o app estiver em modo de teste, adicione como usuário de teste a conta que tem acesso às pastas.
3. Guarde o JSON do cliente fora do repositório e autorize o acesso de leitura pelo navegador.

   ```powershell
   pwsh -File .\scripts\Autorizar-Drive.ps1 -ClienteOAuth 'C:\caminho\cliente-oauth.json'
   ```

4. Reabra a estante. Para verificar mudanças depois, use **Atualizar acervo** nas configurações.

O assistente guarda a credencial em `dados/credenciais/`. Se a permissão vencer ou for revogada, repita a autorização.

## Leitura e listas

- Em **Edições**, escolha uma HQ e clique em **Ler agora**. No leitor, selecione rolagem vertical ou páginas duplas e use o controle de zoom. Ao chegar ao fim, use os botões de capítulo quando houver uma edição vizinha.
- Em **Minha Estante**, abra **Continuar lendo**, **Favoritos** ou **Minhas listas**. Dentro de uma lista, use **Exportar JSON**. Para levar uma lista a outra instalação, importe o JSON em **Minha Estante**. As edições encontradas mantêm a ordem do arquivo.
- Em **Configurações → Arquivos do Drive**, use **Vincular edição** para procurar uma ficha editorial. Os quadrinhos indexados já podem ser lidos enquanto a ficha é preenchida.

## Acesso pelo celular

1. Confirme que a estante abre no PC. Para liberar o acervo a outro leitor, crie a conta em **Configurações → Contas** e conceda acesso ao catálogo.
2. Inicie um túnel do ngrok para a porta da estante.

   ```powershell
   ngrok http 4317
   ```

3. Grave a origem HTTPS informada pelo ngrok em `dados/origem-https.txt` ou use `ESTANTEHQ_ORIGEM_HTTPS`. Reabra a estante.
4. Em **Configurações → Conexão**, copie o endereço ou escaneie o QR code. Entre com sua conta pelo navegador do celular.

O PC e o túnel precisam ficar ligados durante o acesso. Cada endereço tem sua própria sessão. [Limites do plano gratuito do ngrok](https://ngrok.com/docs/pricing-limits/free-plan-limits)
