<p align="center">
  <img src="design/brand/icon-128.png" width="88" height="88" alt="Salve">
</p>

# Salve

[English](README.md) · [Como contribuir](CONTRIBUTING.md) · [Traduções](docs/translations.md) · [Desenvolvimento](docs/development.md)

Converse com uma amiga, mande um áudio para o grupo e entre na sala de voz da comunidade. O Salve reúne tudo isso numa conta Matrix, no Windows e na Web. As ilustrações, os sons e o jeito de falar têm raízes brasileiras. Já há interface em português do Brasil e inglês.

**[Abrir o Salve Web](https://ctrespoo.github.io/salve/web/)** · **[Baixar para Windows x64](https://github.com/ctrespoo/salve/releases/latest/download/Salve-win-Setup.exe)** · [Conhecer o Salve](https://ctrespoo.github.io/salve/) · [Novidades](https://github.com/ctrespoo/salve/releases/latest)

Toque em **Criar conta** para começar no matrix.org. Já tem conta em outro servidor? Abra **Avançado** e cole seu ID Matrix. O Salve Web abre a página de entrada do provedor. Se ele só aceitar senha dentro do aplicativo, use o Salve para Windows. No celular, abra o Salve Web no navegador. Os aplicativos nativos para Android e iOS estão nos [planos do projeto](docs/product.md).

![Conversa particular no Salve com uma imagem, um áudio e uma resposta, usando contas fictícias](design/previews/chat.png)

## O que dá para fazer

É sua primeira vez no Matrix? Abra o **Guia rápido** na tela de entrada ou pressione `F1` no Salve. Ele explica conta, conversas, comunidade e privacidade sem abrir outro site.

### Conversas e grupos

- **Converse em particular ou em grupo.** Responda, reaja, edite e formate o texto. Use `||barras duplas||` para esconder um spoiler. Selecione até 32 mensagens para copiar, salvar ou encaminhar de uma vez.
- **Grave um áudio no computador.** Continue ouvindo ao trocar de conversa. Envie fotos e arquivos e edite as legendas sem reenviar o anexo. Na prévia, você pode criar uma cópia sem os dados da câmera. Use figurinhas do Salve ou de pacotes da comunidade. Você também pode transformar uma foto em figurinha.
- **Digite `/` para ver atalhos** como `/enquete`, `/apelido` e `/data`. Use `/eu acena` para enviar uma [ação do Matrix](https://spec.matrix.org/latest/client-server-api/#memote) ou `//eu acena` para enviar o texto literal.
- **Combine os planos da turma** com enquetes, mensagens fixadas e tópicos. Filtre a lista de tópicos para ver só aqueles em que você participou.
- **Combine um ponto de encontro** com `/local`. Confira a conversa e o lugar antes de enviar. O mapa só abre se você escolher.
- **Envie um contato** pelo botão **+**. Confira quem vai receber o link do perfil antes de enviar. Salve contatos na conta Matrix ou mostre o QR Code de um perfil ou de uma sala. Você pode criar um link que leva a pessoa direto ao Salve Web para confirmar a entrada.

### Para encontrar depois

- **Organize as conversas** em listas como Família ou Trabalho. Fixe, marque como favorita ou arquive uma conversa. Essas escolhas e as mensagens salvas acompanham sua conta nos aparelhos com Salve. Os rascunhos ficam no aparelho em que você escreveu.
- **Mande mensagens para você** e guarde lembretes, links, áudios e arquivos em uma conversa criptografada entre seus aparelhos.
- **Alterne entre conversas** com `Alt+↑/↓`. Acrescente `Shift` para ir direto às conversas ou canais com mensagens não lidas na lista. Os atalhos pulam salas de voz e convites.
- **Busque mensagens no aparelho** em conversas, canais e itens salvos com `Ctrl+Shift+F`. Use `Ctrl+F` na conversa aberta ou pule para uma data com `Ctrl+G`. Navegue pelas mídias e links ou abra um link Matrix com `Ctrl+K`.

### Comunidades e chamadas

- **Explore as salas públicas** do provedor Matrix e peça um convite quando for possível. Organize sua comunidade com espaços Matrix, categorias, canais, cargos e moderação. Reordene categorias, mova canais e gerencie endereços curtos e a divulgação no diretório público.
- **Compartilhe a tela com mais privacidade.** Durante a transmissão, o Salve pausa os avisos e oculta as prévias na lista de conversas por padrão. As conversas abertas continuam visíveis. Veja os [limites dessa proteção](docs/privacy.md#screen-sharing-privacy).
- **Encontre o pessoal na sala de voz** com um provedor compatível com MatrixRTC. Compartilhe uma janela ou escolha a qual transmissão assistir enquanto conversa pelo chat. O indicador de fala acompanha o som do microfone. Em **Configurações → Voz e vídeo**, ajuste o cancelamento de eco e a supressão de ruído, entre no mudo ou ative “Pressionar para falar” com F8.

### Perfil e aparelhos

- **Dê a sua cara ao Salve** com tema claro ou escuro, quatro fundos ilustrados e um apelido por grupo ou canal. Escolha um nome e uma foto públicos. Quando o provedor permitir, adicione uma capa e escreva uma bio.
- **Escolha quando receber avisos.** Acompanhe menções na central de avisos (`Ctrl+Shift+Space`), crie alertas por palavra-chave e controle as prévias de notificação e as confirmações de leitura. Use Não perturbe para pausar os alertas ou oculte só a contagem de não lidas na janela ou aba. No Windows, você pode pausar ou retomar os avisos pelo menu da bandeja.
- **Use o Salve Web no celular.** Instale pelo menu do navegador quando disponível. Para abrir o app sem internet, salve os arquivos em **Configurações → Sobre o Salve**.
- **Continue em segundo plano no Windows** ativando o ícone da bandeja. O início automático ao entrar no sistema é opcional. Para encerrar o programa, use “Sair do Salve” no ícone da bandeja.
- **Confira os aparelhos conectados** e encerre outras sessões de contas com senha. No login pelo navegador, use a página de gerenciamento do provedor quando disponível.

O Salve se conecta diretamente ao seu provedor Matrix. Ele precisa oferecer sincronização compatível com sliding sync. Chamadas e transmissões também precisam de MatrixRTC com um serviço de mídia LiveKit compatível. As mensagens e chamadas não passam pelo GitHub. O Salve não acessa contas do WhatsApp ou Discord.

## Como compilar localmente

No Windows x64, instale o Rust estável e as ferramentas de C++ do Visual Studio com o SDK do Windows. Na pasta do projeto, rode no PowerShell os comandos abaixo.

```powershell
./scripts/setup.ps1
cargo run --locked -p salve-desktop
```

Para explorar as telas com pessoas fictícias e mídia local, rode `cargo run --locked -p salve-ui --example demo`. Acrescente `-- en` para usar inglês. A demonstração funciona sem conta Matrix.

Para gerar o site e o aplicativo Web, rode `./scripts/web.ps1 -Pages`. Sirva a pasta `dist/pages` por HTTP local ou HTTPS em uma origem dedicada. A página inicial fica na raiz e o aplicativo em `web/`. Abrir o HTML direto do disco não carrega o aplicativo. A versão para Pages usa o login pelo navegador no site do provedor.

O [guia de desenvolvimento](docs/development.md) reúne os pré-requisitos, testes e ferramentas opcionais. Não é preciso instalar Docker para usar ou distribuir o Salve.

## Como ler os sinais das mensagens

| Em uma conversa particular | O que significa |
| --- | --- |
| Relógio | Na fila ou enviando |
| Um sinal | O servidor Matrix aceitou a mensagem |
| Dois sinais | Um dispositivo compatível confirmou que recebeu a mensagem |
| Dois sinais coloridos | A pessoa enviou uma confirmação pública de leitura |

A confirmação intermediária é uma extensão do Salve. Com outros clientes Matrix, a mensagem pode passar direto de enviada para lida. A ausência de uma confirmação não prova que a pessoa ainda não leu. Veja os detalhes de [privacidade e compatibilidade](docs/privacy.md).

## Para quem vai contribuir

- [Visão do produto](docs/product.md)
- [Arquitetura](docs/architecture.md)
- [Ambiente de integração](infra/dev/README.md)
- [Publicação e atualizações assinadas](docs/releases.md)
- [Como comunicar um problema de segurança](SECURITY.md)
- [Origem das artes](design/ASSETS.md)

O Salve usa a [licença MIT](LICENSE). Código, fontes, ícones e dados de terceiros preservam as licenças de origem. Veja os [créditos e avisos](THIRD_PARTY.md).
