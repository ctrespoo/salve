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

Os nomes, termos de busca e tons dos emojis vêm do pacote `emojibase-data` 18.0.0, em português e inglês, sob a [licença MIT](EMOJIBASE-LICENSE). O catálogo é local. As licenças aparecem em Configurações → Sobre o Salve.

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
| `atividade` | Abra a primeira comunidade e expanda o resumo de entradas. |
| `aberta nova` | Entre na comunidade e abra a atividade e o aviso de criptografia. Combine com `publica` para comparar o aviso. |
| `fixadas` | Abra o alfinete. Busque “curva” com Ctrl+F e abra o resultado antigo. |
| `chamada outro`, `chamada conectando`, `chamada queda` | Veja outro aparelho, o início da conexão ou uma falha seguida de nova tentativa. |
| `favorita` | Digite um rascunho antes de mudar de conversa. Arraste a divisória da lista. |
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
| `lento` | Cada comando aguarda três segundos. Entre em uma sala de voz e aguarde mais 1,8 s pela publicação do microfone. Envie uma foto para acompanhar a entrega. |
| `lento falhar` | O primeiro pedido de ação falha. Tente criar um grupo com foto e repita sem preencher de novo. |
| `lento arquivo` | O seletor de anexos fornece um CSV. |
| `lento offline`, `lento envio` | Envie uma mensagem para ver a fila ou repetir um envio que falhou. |
| `envio` | O servidor não responde ao primeiro envio. A mensagem fica na fila e é confirmada após 11 segundos. Também dá para tentar agora ou descartar. |
| `recebida` | Chamada recebida. |
| `chamada` | Grade de participantes. Clique em Transmitir e alterne entre janela e tela. |
| `chamada audio` | Escolha da captura com áudio disponível. |
| `transmitindo`, `falha` | Transmissão local ativa ou falha de captura. |
| `assistir` | Transmissão remota com conversa. Experimente enviar uma mensagem e estreitar a janela. |
| `atualizacao` | Atualização pronta para instalar. |

Use Ctrl+K para trocar de conversa, Ctrl+F para buscar na conversa e Ctrl+End para voltar ao presente. No campo vazio, ↑ edita a última mensagem própria. Ctrl+E abre o seletor de emojis. Digite `@nome` ou `:nome` e use as setas e Enter para inserir a sugestão. Enter envia, Shift+Enter quebra a linha e Esc fecha a camada atual. O botão direito abre ações no próprio item.

Ctrl+, abre os ajustes. Ctrl+Shift+M alterna o microfone e Ctrl+Shift+D alterna a escuta da chamada. Dois cliques no divisor restauram a largura inicial da barra lateral. O Salve lembra o último canal aberto de cada comunidade durante a sessão.

No seletor, Enter insere o primeiro emoji da busca. Shift+clique permite inserir vários. Na foto aberta, use +, − e 0 para ampliar, reduzir e voltar ao tamanho inicial. No encaminhamento, marque os destinos e confirme no botão de envio.

O serviço de exemplo roda em memória. As imagens de câmera e de jogo são
quadros fixos. O exemplo simula o microfone, o seletor de arquivos e a
reprodução. Registra no terminal pedidos de som, preferências, notificações,
links e gravação de arquivos. Não instala atualizações nem exige conta Matrix.
Os dados estão em `examples/` e ficam fora da biblioteca.

## Cenários de integração

Passe os nomes ao exemplo depois de `--`. Combine com `claro` ou `en`.

- `trechos ancora` simula uma busca que começa sem resultados. Busque “sabado” e abra o treino. Carregue as seguintes para trocar os identificadores locais sem perder a posição. Reinicie o exemplo, repita a busca e envie uma mensagem do histórico.
- `links` traz um link do Matrix na conversa com Bia. Abra com um clique, cole no campo de mensagem vazio ou use Ctrl+K. Quando já existe um rascunho, a colagem insere o texto.
- `recibos fixadas marcada` mostra a leitura registrada mais adiante, as fixadas consultadas sob demanda e o Café das seis marcado como não lido sem contador.
- `saida` inicia com o headset selecionado. O terminal registra a saída recebida pela plataforma.
- `chamada outro reconectar` simula um segundo aparelho da mesma conta e uma interrupção temporária da conexão.
- `assistir web cobertura` usa o modo de sobreposição da Web e imprime as áreas reservadas pela interface. Não há vídeo nesse modo de diagnóstico.
- `formato` mostra títulos, citação, listas, tabela, bloco de código, prévia multilinha e emojis sem glifo.
- `eco lento` separa a chegada da mensagem e a confirmação do pedido em 1,9 s. Também atrasa a confirmação de saída depois do desligamento da chamada.
- `mudancas` mostra edição, exclusão e reação pendentes e um arquivo aguardando confirmação após o upload.
- `recusar` exibe a alteração por três segundos e simula a recusa de edição, exclusão ou reação.
- `canais-tardios` separa a resposta da criação da comunidade e a chegada dos canais por 3,2 segundos.
- `queda-rede` falha na primeira indicação de digitação, antes da queda detectada pelo sync. Digite nos primeiros 4 segundos.
- `chamada queda-total` interrompe a transmissão e derruba a chamada. Use “Tentar de novo” para recuperar a voz.
- `envio` simula o reenvio automático. `servidor` mantém os envios na fila com a internet disponível. `voltar-rede` simula uma queda de cinco segundos.
- `perdida` inclui uma chamada perdida de Rafa na lista. `registro` mostra os três resultados de chamada na conversa com Bia.
- `parcial` simula uma comunidade criada sem dois dos canais iniciais. `outra-janela` simula a chamada assumida em outra janela.
- `queda` faz a primeira tentativa emitir tanto a falha da chamada quanto o erro do pedido.
- `chamada publicar`, `chamada retomar` e `chamada perder` mudam o estado da transmissão após seis segundos. `chamada mic-incerto` simula uma pessoa entrando enquanto as outras já estão conectadas.
- `assistir primeiro-quadro` atrasa a chegada da imagem em seis segundos.
- `dmconvite sync-tardio` confirma a entrada antes de atualizar a conversa. `audio-lido` mostra um áudio com diferença de dois segundos entre prévia e mensagem.
- `recusar apagar` recusa uma edição e permite apagar a mensagem depois. `fila-lenta` aguarda mais de dez segundos para confirmar alterações.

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
