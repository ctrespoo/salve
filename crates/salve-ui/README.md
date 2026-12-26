# Salve UI

O aplicativo fornece `salve_ui::Assets` em `.with_assets(...)` e chama
`salve_ui::open(platform, connected, cx)` no início do GPUI. A interface
registra a Manrope, aplica o tema e consome os eventos de `Connected`.
As preferências são lidas e gravadas por `Platform`. Sem preferências salvas,
a janela abre em português do Brasil e no tema escuro.

## Abertura e atualização

No Windows, `open_splash(platform, poll, done, cx)` inicializa o GPUI Kit e as fontes uma vez.
A consulta inicial evita abrir uma janela se a atualização já terminou. Durante a abertura
a consulta é repetida a cada 60 ms na thread da interface. O serviço de atualização deve
executar a transferência fora dessa thread. Ao receber `SplashState::Done`, a interface
chama `done`, que pode chamar `open`. A janela inicial fecha quando a principal já abriu.
Se a pessoa fechar a abertura, a interface interrompe as consultas.

## Recursos

As duas faces estáticas em `fonts/` vêm de `design/fontes/Manrope.ttf` e usam a
[licença OFL da fonte original](../../design/fontes/OFL.txt). Os nomes internos
Salve Text e Salve Display evitam que o sistema substitua os pesos no carregamento.
As instâncias usam os pesos 600 e 800, com avanços reduzidos em 0,008 e 0,032 em,
respectivamente. A fonte variável e a licença continuam embutidas. Durante o build,
os SVGs da marca são rasterizados em 1× e 2× com quatro amostras por eixo.

## Demonstração no Windows

Na raiz do repositório, em PowerShell, execute

```powershell
$env:CARGO_TARGET_DIR = 'A:/projetos/salve/target/codex'
cargo run -p salve-ui --example demo
cargo run -p salve-ui --example demo -- entrada web
cargo run -p salve-ui --example demo -- assistir claro en
```

Redimensione a janela normalmente. Os argumentos também podem ser combinados
na variável `SALVE_DEMO`, separados por espaços. Use um cenário de cada vez.
Acrescente `claro` e `en` a qualquer cenário. A engrenagem abre as preferências
para mudar tema, idioma e som durante o uso.

| Cenário | Como chegar às telas |
| --- | --- |
| `abertura` | Procura, baixa, reinicia e abre a janela principal. Acrescente `procurando`, `indefinido`, `baixando` ou `reiniciando` para permanecer em uma etapa. |
| `iniciais nova` | Abra a primeira comunidade. O canal geral mostra a sala recém-criada, com atividade expansível. |
| `iniciais convite` | Abra o convite no topo de Conversas para ver quem convidou e entrar ou recusar. |
| `aparelho` | A conversa inicial tem doze mensagens protegidas e oferece confirmação ou recuperação. |
| `300` | Abra Membros na primeira comunidade. O terminal registra os pedidos de avatar para testar a rolagem. |
| `markdown` | Negrito, links e seleção de texto. O exemplo registra os links acionados no terminal. |
| `entrada senha`, `navegador web` | Simule uma senha incorreta ou a autorização pelo navegador com clique explícito. |
| `sessao` | Falha ao abrir a sessão salva. Troque o provedor e confira o exemplo de usuário. |
| `emojis` | Verificação de aparelho com os nomes dos emojis no idioma da interface. |
| `atendeu claro` | A ligação toca por cerca de seis segundos. O cronômetro começa no atendimento. |
| `sem-nome` | Em Segurança e dispositivos, o segundo aparelho não tem nome. |
| `recusou`, `expirou` | Após cerca de três segundos, a ligação volta à conversa com o motivo e sem marcador vazio. |
| `sem-imagem direta` | Aguarde oito segundos sem vídeo. Desligue e religue a câmera para ver a imagem voltar. |
| `chamada direta` | Chamada individual. |
| `chamada negada`, `chamada camera`, `chamada microfone` | Avisos de permissão de captura, câmera e microfone. |
| `chamada audio miniaturas` | Abra Transmitir e troque de janela ou desligue o áudio. As miniaturas mudam por cerca de 14 segundos. |
| `assistir fim` | A transmissão termina enquanto a chamada continua. |
| Sem argumentos | Cole uma imagem no campo de mensagem ou use o botão de anexo. Clique na miniatura para ampliar e pressione Esc para voltar ao rascunho. |
| `midia`, `edicao`, `anexo` | Simule falha ao carregar a foto, editar uma mensagem ou enviar um arquivo. |
| `chave` | Ative a recuperação em Segurança para testar a confirmação de armazenamento da chave. |
| `leitura` | Conversa silenciada com mensagens pendentes. O terminal registra o envio da confirmação de leitura. |
| `longas`, `sequencia` | Texto extenso e mensagens seguidas da mesma pessoa, na conversa inicial e em geral. |
| `nomes`, `iniciais`, `200`, `reduzido` | Nome longo, avatares sem foto, texto de mensagens a 200% e redução de movimento. Esses argumentos podem ser combinados com os anteriores. |
| `entrada web` | Entrada com download do Windows. Clique no provedor ou em criar conta. Retire `web` para a entrada nativa. |
| `navegador` | Espera pela autenticação externa. |
| Sem argumentos | Conversa privada. Abra Café das seis para ver um grupo. Use o lápis e escolha um grupo para criar outro. |
| Sem argumentos | Abra a primeira comunidade, os membros e uma pessoa para moderar. Em Segurança e dispositivos, abra a recuperação de chaves. |
| `verificar` | Comparação dos códigos de verificação. |
| `vazio`, `carregando`, `erro`, `offline` | Estados de sincronização e da conversa. No cenário de erro, tente novamente. |
| `envio` | A primeira mensagem enviada falha. Abra as ações da mensagem para reenviar ou descartar. |
| `recebida` | Chamada recebida. |
| `chamada` | Grade de participantes. Clique em Transmitir e alterne entre janela e tela. |
| `chamada audio` | Escolha da captura com áudio disponível. |
| `transmitindo`, `falha` | Transmissão local ativa ou falha de captura. |
| `assistir` | Transmissão remota com conversa. Experimente enviar uma mensagem e estreitar a janela. |
| `atualizacao` | Atualização pronta para instalar. |

Use Ctrl+K para pesquisar, Enter para enviar uma mensagem, Shift+Enter para
quebrar a linha e Esc para fechar um diálogo ou voltar.

O serviço de exemplo roda em memória. As imagens de câmera e de jogo são
quadros fixos. O exemplo simula o microfone, o seletor de arquivos e a
reprodução. Registra no terminal pedidos de som, preferências, notificações,
links e gravação de arquivos. Não instala atualizações nem exige conta Matrix.
Os dados estão em `examples/` e ficam fora da biblioteca.

## Verificação

```powershell
cargo check -p salve-ui -p salve-i18n --target x86_64-pc-windows-msvc
cargo check -p salve-ui -p salve-i18n --target wasm32-unknown-unknown
cargo test -p salve-ui -p salve-i18n --lib
cargo test -p salve-ui --example demo --features driver
cargo clippy -p salve-ui -p salve-i18n --all-targets
```

Para automação local, compile o exemplo com `--features driver`. O driver
do GPUI Kit aceita comandos pela entrada padrão com `GPUI_KIT_DRIVER=stdin`.
O recurso fica desativado por padrão.
