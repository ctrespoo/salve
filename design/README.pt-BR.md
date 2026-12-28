# Salve · Guia visual e sonoro

[Comparar as telas](index.html) · [Ver a identidade](brand/identity.png) · [Valores de implementação](tokens.json) · [Mapa de sons](sounds/events.json) · [Origens e licenças](ASSETS.md)

![Balão sorridente, assinatura Salve, Manrope, cores e ilustração das lajes](brand/identity.png)

Este guia preserva os estudos visuais originais. As pranchas são protótipos de referência. Veja também as [capturas do cliente de demonstração](previews/) e o [guia em inglês](README.md). Em diferenças de comportamento, consulte a [visão do produto](../docs/product.md) e os [controles de privacidade](../docs/privacy.md).

A ideia da marca é um cumprimento de uma laje para outra. O arco pontilhado une as duas pessoas na entrada. Na marca, esse gesto vira dois raios saindo de um balão inclinado. Dentro do aplicativo, o amarelo marca o lugar em que você está e a ação que pode tomar. A cor mais intensa da tela deve vir daquilo que os amigos compartilham.

## Comece pela partida

![Bia transmite uma corrida enquanto Ian participa da chamada e escreve no canal geral](studies/escuro/06-assistir.png)

Abra [a galeria local](index.html) no navegador, use ← e → para percorrer a sequência e T para comparar os temas. Clique na imagem para ver os pixels originais. São 29 pranchas de 1440 × 900 em cada uma das pastas [escuro](studies/escuro/) e [claro](studies/claro/). São referências estáticas de design para o cliente GPUI. Os controles da galeria servem à revisão.

| Percurso | Pranchas na ordem de uso |
| --- | --- |
| Entrar pela Web | 01 Entrada → 02 Provedor → 28 Navegador ou 21 Cadastro |
| Combinar a partida | 03 Conversa privada · 29 Criar grupo → 20 Grupo · 22 Receber chamada |
| Entrar na comunidade | 04 Canal e salas → 05 Chamada → 06 Assistir com o chat aberto |
| Mostrar uma partida | 07 Janela ou 08 Tela → 26 Áudio disponível → 09 Transmitindo → 25 Fim inesperado |
| Cuidar do canal | 10 Membros → 11 Moderação |
| Conta e preferências | 12 Aparência e idioma · 27 Som · 13 Verificar dispositivo · 14 Recuperar chaves |
| Variações de estado | 15 Vazio · 16 Sincronização · 17 Erro · 18 Sem conexão · 19 Atualização do Windows |
| Checar textos em inglês | 23 Entrada · 24 Assistir. Nomes de canais e mensagens continuam no idioma dos autores. |

**Teste de leitura.** Na 06, deve ser possível dizer quem transmite, quem fala, quem está sem microfone e onde escrever sem mover o ponteiro. Verifique essa mesma composição em [tema claro](studies/claro/06-assistir.png). A foto da partida é ilustrativa. Resolução e taxa de quadros da captura ficam para o teste do produto.

## Marca e recursos

- **Assinatura.** `brand/logo-dark.svg` vai sobre fundo escuro e `logo-light.svg` sobre claro. PNG transparente em 1360 × 400. Largura habitual de 132 e mínima de 102. Reserve ao redor um quarto da altura. Use a versão entregue, sem redigitar as letras nem girar o desenho.
- **Símbolo.** `brand/symbol.svg` no topo da navegação, 43 × 43. Em fundos que comprometem a leitura, use o ícone com base amarela. Em texto corrido, escreva **Salve**.
- **Aplicativo.** `brand/icon.svg` e PNG de 1024, mais PNGs de 16 a 512. `brand/salve.ico` inclui 16, 20, 24, 32, 40, 48, 64, 128 e 256 px. Até 24 px use a variante com rosto maior e traço reforçado. A Web tem `brand/favicon.svg`, PNG de 64 e ICO de 16, 32 e 48. Não recorte o fundo arredondado de novo.
- **Arte.** Use `art/lajes.png` em 3∶4, sem escrever sobre os personagens. Reserve a mesma ilustração para ambos os temas. `art/curva.png` e `art/retratos.png` são conteúdo de demonstração. A grade de retratos tem nove recortes quadrados de 418 px, em três colunas. Da esquerda para a direita, Bia, Rafa, Yumi / Caio, Ian, Luna / Biscoito, Dani, Nico. No produto, prefira o avatar fornecido ou iniciais.
- **Ícones.** SVG Lucide de 24 unidades, traço de 2, pontas redondas. Use 16 para metadados, 20–22 em controles e 24 no trilho. Resolva `currentColor` com a cor semântica antes de rasterizar. Emblemas de comunidade recebem uma máscara quadrada com raio 16 em 46 px. Pessoas e grupos de conversa usam círculo. As duas ilustrações de estado em `art/` medem 200 × 146, com largura de uso de 174.

## Cor e contraste

O escuro é o padrão na primeira abertura. Claro e “Do sistema” são escolhas explícitas, lembradas por dispositivo, inclusive antes de entrar. Resolva `core` e um dos objetos de tema de [tokens.json](tokens.json) no mesmo ponto para Windows e Web. Os valores são sRGB. A troca de tema mantém dimensões, rolagem, foco, ilustrações e conteúdo de vídeo.

| Função | Chaves | Escuro | Claro |
| --- | --- | --- | --- |
| Trilho / lista / conversa | rail / side / bg | #14151B / #1C1D25 / #22232C | #F0EFF3 / #F9F9FB / #FFFFFF |
| Superfície / controle / ponteiro | panel / soft / hover | #2B2D38 / #333541 / #393B49 | #F2F2F6 / #E9E9F0 / #E2E2EB |
| Texto / apoio | fg / sub | #F7F7FA / #B2B4C4 | #191A22 / #56596B |
| Seleção, texto sobre fundo | accent / tint | #FFD052 / #463C27 | #845100 / #FFF2C6 |
| Balão enviado | mine | #514329 | #FFE9A4 |
| Falando / sucesso | ok / good | #64DFB0 / #203D38 | #096849 / #DAF5E9 |
| Erro / fundo de alerta | bad / risk | #FF9394 / #492C35 | #B01E38 / #FFE7EA |
| Divisória / borda de campo | line / edge | #383A46 / #696D80 | #E2E2E9 / #858593 |
| Foco | focus | #9EC8FF | #215BBB |

Ação principal com `ink` sobre `sun` (#17181E sobre #FFCA38). Links e seleções claras usam âmbar escuro. Sair da chamada usa branco sobre `danger`. O selo “AO VIVO” usa branco sobre `live`. Reserve o vermelho sólido para ações de interrupção ou indicadores explícitos. Autores podem usar `pink`, `violet`, `blue` e `ok` com atribuição estável e nome sempre visível.

| Contraste calculado a partir dos valores sRGB | Escuro | Claro |
| --- | ---: | ---: |
| Texto principal sobre conversa | 14,60∶1 | 17,32∶1 |
| Texto auxiliar sobre painel | 6,66∶1 | 6,19∶1 |
| Texto de seleção sobre seleção | 7,44∶1 | 5,94∶1 |
| Texto sobre ação principal | 11,60∶1 | 11,60∶1 |
| Borda de campo sobre conversa | 3,05∶1 | 3,64∶1 |

Metas de projeto de 4,5∶1 para texto comum e 3∶1 para contornos funcionais. `line` apenas separa áreas. Em vídeo ou foto, coloque nomes e relógio sobre uma base de tinta com 86% de opacidade. Um traço, rótulo ou ícone deve acompanhar a cor de estado.

## Tipografia e medidas

Carregue [Manrope variável](fonts/Manrope.ttf) nos dois alvos. Defina explicitamente o peso em cada estilo. Se o renderizador expuser só pesos inteiros de centenas, aproxime 650 e 750 para 700. Use a fonte do sistema para glifos ausentes e a de emoji da plataforma para reações do usuário.

| Estilo | Corpo / entrelinha em px lógicos | Peso |
| --- | --- | --- |
| Boas-vindas | 36 / 45 | 800 |
| Página / diálogo | 28 / 35 e 24 / 30 | 800 |
| Título de conversa | 20 / 25 | 800 |
| Mensagem / mensagem lateral | 16 / 23 e 14 / 20 | 500 |
| Interface / nome | 15 / 22 | 500 e 750 |
| Botão / campo | 14 / 20 e 15 / 22 | 750 e 500 |
| Ajuda / hora | 13 / 19 e 12 / 18 | 600 |
| Seção | 12 / 18, caixa alta, espaçamento de 1,15 | 800 |

Em títulos, aproxime as letras em 0,04 em. Mantenha identificadores, números e mensagens sem compressão. Use números tabulares no cronômetro e na comparação de dispositivos.

- **Base.** Grade de 4 px lógicos. Espaço de 8 entre ícone e rótulo, 12–16 dentro de controles, 20–24 entre blocos e 32 nas laterais da conversa. Raios de 8 em itens pequenos, 12 em controles, 18 em balões, 20 em vídeos e 24 em diálogos. Bordas de 1. Arredonde a posição na escala física final para evitar linhas borradas.
- **Janela de referência.** Trilho de 80, lista de 326, conteúdo flexível, cabeçalho de 80. Linhas de conversa de 75 com avatar de 46. Em configurações, limite a coluna de leitura a 760. Na entrada, formulário de até 410, campos de 50 e arte ocupando até metade da largura. Mantenha o download de Windows à vista na Web. Oculte-o no app instalado.
- **Assistindo.** Recolha a lista de canais, mantenha o trilho de 80 e reserve 354 para o chat. No espaço central de 1006, use margens de 24 e vídeo de até 958 × 539 em 16∶9. Ajuste pela menor dimensão disponível, preserve a proporção da fonte e use faixas neutras para as sobras. Nunca corte a interface do jogo. Participantes ocupam uma faixa de 94, controles uma de 108.
- **Redimensionamento.** Abaixo de 1200 reduza o chat até 300, as margens até 16 e a faixa de participantes para avatares. Abaixo de 960 recolha a lista em gaveta. Se sobrarem menos de 560 para a transmissão, empilhe vídeo e conversa. Abaixo de 720 mostre uma coluna com Voltar, vídeo fixado no alto e comandos de voz sempre alcançáveis. O teclado deve deslocar o compositor para cima. Na entrada estreita, retire a ilustração antes de reduzir campos ou esconder o download.
- **Pouca altura.** Cabeçalho e compositor ficam visíveis. Role o histórico dentro do espaço restante. Permita rolagem no formulário e no corpo dos diálogos. Com aviso de rede, preserve a última mensagem e o campo de escrita. Reduza o espaço entre linhas de participantes antes de reduzir o vídeo.


## Componentes e comportamento

### Entrada e conta

Mostre o provedor antes das credenciais. Explique “É onde você criou sua conta Matrix”. Se a pessoa digitar o identificador completo, deixe o domínio visível. Mostre os métodos de entrada disponíveis para aquele provedor. Ao abrir o navegador, preserve o contexto do pedido e permita cancelar ou reabrir. Explique quando o provedor não aceita cadastro. Reserve uma linha de erro junto ao campo envolvido.

Na verificação, identifique os dois dispositivos e exiba os valores fornecidos pela sessão na ordem recebida. Os três grupos de números na prancha 13 são fictícios. Nunca confirme por tempo ou por Enter no diálogo recém-aberto. Divergência ou cancelamento deve manter o estado pendente. Na recuperação, distinga chave de backup e senha de acesso. Oculte a chave, permita colar, exiba erro junto ao campo e ofereça voltar à verificação por outro dispositivo.

### Conversas e comunidades

- **Navegação.** A primeira posição do trilho leva às conversas privadas e grupos. O botão de escrever oferece procurar alguém pelo identificador e criar grupo. O sinal de mais no trilho cria ou adiciona comunidade. Mostre o nome ao apontar ou focar cada emblema. Indique a seleção com forma, texto em destaque e cor.
- **Privada.** Recebidas à esquerda em `panel`, enviadas à direita em `mine`. Limite a largura ao menor valor entre 620 e 72% do histórico. Raio de 18 e canto inferior externo de 5. Use recuo de 16, relógio de 12 e marca de envio distinta de confirmação de leitura. O cadeado abre detalhes da proteção real da conversa. Mostre estado separado na chamada.
- **Grupo e canal.** Alinhe as mensagens em uma coluna com avatar, autor e tempo. Separe autores por 24 e mensagens seguidas por 6. Reserve uma linha para “Novas mensagens”. No canal, preserve o nome precedido de # no cabeçalho e no compositor. Para sala de voz, use o alto-falante e mostre quem entrou logo abaixo. Uma sala vazia permanece no lugar.
- **Compositor.** Altura inicial de 64 ou 52 na lateral. Anexos à esquerda, reação e mic à direita. Ao digitar, trocar mic por `send-horizontal`. Crescer até seis linhas e então permitir rolagem. Enter envia, Shift+Enter insere linha. Durante composição de caracteres, respeitar a confirmação do teclado. Para voz, exibir duração, forma de onda, cancelar e enviar. Não confundir o gravador com o microfone da chamada.
- **Mensagem.** Ao apontar ou focar, ofereça responder, reagir e mais ações. Citação com autor, trecho e barra de 3 à esquerda. Clique leva à origem, se disponível. A reação traz símbolo e quantidade. Reserve 16 abaixo se a reação passar da borda. Disponibilize editar e apagar conforme autoria e permissão. Marque edições e avise antes de remover.
- **Mídia.** Miniatura proporcional com abrir, legenda e progresso. Vídeo com reprodução e duração. Arquivo com extensão, peso e download. Se o provedor recusar o envio, preserve o texto, indique o limite quando conhecido e ofereça substituir o arquivo. Mantenha o motivo perto do item que falhou.
- **Membros.** Mostre o canal em toda operação de moderação. Nome, identificador completo e autoridade na sala ajudam a escolher a pessoa certa. Confirme remoção, banimento ou mudança de permissão com ação, pessoa e canal por extenso. Só ofereça ações autorizadas. Mostre em avisos quem pode publicar.

### Voz, câmera e transmissão

1. Uma chamada direta oferece **Atender** e **Recusar**. Ao chamar, use o retrato com “Chamando…” e **Cancelar**. Entrar em sala aberta dispensa tocar para os demais. Ao navegar para fora da sala, mantenha o resumo de voz com microfone e saída.
2. A grade usa 18 de intervalo. Quem fala recebe contorno de 3 e símbolo de áudio. Quem silenciou o microfone tem ícone cortado junto ao nome. Câmera desligada mostra retrato sobre fundo tonal. Evite reordenar participantes a cada fala.
3. **Transmitir** abre escolha de fonte, prévia, condição do áudio e confirmação explícita. Janela é a primeira opção. Tela inteira pede aviso sobre notificações. Se a plataforma impuser seletor nativo, respeite-o e adapte a confirmação aos dados disponíveis. Mostre o nome da fonte escolhida. Sem som do jogo, diga o que continua audível e ajuste o texto ao estado real do microfone.
4. O espectador escolhe **Entrar e assistir** ou **Assistir** se já estiver na voz. Volume do jogo pertence ao vídeo. Microfone, câmera e saída pertencem à chamada. Mantenha o campo de texto disponível enquanto se assiste. Oculte controles sobrepostos após 2 s de inatividade e revele com ponteiro, foco ou toque. Mantenha a identificação da fonte e a saída fora da imagem.
5. Quem compartilha vê a faixa “Transmitindo”, a fonte e **Ver prévia**. Em falha, recusa ou fechamento, remova o estado ao vivo, preserve a chamada quando possível e ofereça escolher de novo. Retomar a captura exige nova autorização. Se o provedor não oferecer chamadas ou transmissão, explique a indisponibilidade junto à ação e mantenha as mensagens.

| Ação | Inglês | Efeito visível |
| --- | --- | --- |
| Parar de assistir | Stop watching | Volta à grade. Os outros continuam assistindo. |
| Parar transmissão | Stop sharing | Remove a própria fonte para todos. A conversa continua. |
| Sair | Leave | Sai da chamada e encerra a própria captura. Os demais continuam na sala. |
| Transmitir sem áudio do jogo | Share without game audio | Inicia somente a fonte confirmada. Mantém o microfone no estado anterior. |

### Estados, foco e movimento

| Situação | Resposta |
| --- | --- |
| Primeiro acesso | Ilustração, uma frase e ações para contato ou grupo. Não exibir conversas simuladas. |
| Carregando | Esqueletos simples e rótulo de sincronização. Preservar histórico já visível. |
| Erro | O que falhou, consequência e ação para tentar de novo. Evitar código técnico como título. |
| Sem conexão | Faixa persistente. Se houver fila local, marcar pendentes com relógio e “Na fila”. Sem fila, conservar rascunho e oferecer reenviar. |
| Atualização do Windows | Janela central de 526 com versão, tamanho, notas e “Mais tarde”. Durante chamada, adiar a interrupção. Ao baixar, mostrar progresso. Em falha, oferecer nova tentativa. Nunca reiniciar a partir de uma contagem regressiva. |

No ponteiro, aplicar `hover` aos controles neutros. Na pressão, escurecer o fundo em 6% sem deslocar o rótulo. Em espera, reservar a largura do botão e trocar o ícone por indicador. Manter explicação de indisponibilidade legível. Foco de teclado com anel `focus` de 2 e intervalo de 2. Alvos preferenciais de 40 no computador e 48 no toque. Expandir a área ativa dos ícones compactos sem sobrepor os vizinhos.

Tab percorre navegação, lista, cabeçalho, conteúdo e compositor. Dentro de listas, setas mudam o item ativo. Ctrl+K busca. Escape fecha a camada superior e devolve o foco à origem. Restrinja o foco ao diálogo aberto. Em ações de risco, comece no cancelamento. Rotule controles sem texto e anuncie alterações de conexão, microfone e transmissão sem depender dos sons.

Transição de cor de 120 ms. Painéis entram em 180 ms, desacelerando nos últimos 8 px. Diálogos usam opacidade e deslocamento vertical de 6 px em 160 ms sobre tinta escura a 57%. Não anime o tamanho do vídeo durante a partida. “Reduzir movimento” elimina deslocamentos, pulsos e animações dos esqueletos.

### Português e inglês

A primeira abertura usa o idioma do aparelho quando disponível. O aplicativo oferece português brasileiro e inglês. Prefira verbos diretos e frases curtas. Use “você” nas instruções. O tom informal das mensagens pertence aos participantes. Avisos de segurança e erros usam linguagem literal.

Meça o texto localizado com a fonte carregada. Use largura de conteúdo com recuo lateral mínimo de 16 nos botões. Teste crescimento de 40% e escala de texto até 200%. Empilhe ações quando não couberem. Permita quebra no título e no texto de ajuda. Use reticências apenas em prévias ou nomes que possam ser consultados por inteiro. Na confirmação, quebre identificadores longos e preserve o domínio. Traduza frases inteiras, inclusive plurais e ordem dos nomes. Formate hora e data conforme a localidade.

## Som

O timbre comum é uma batida de madeira, próxima de uma marimba. A direção do intervalo ajuda a reconhecer a mudança sem desviar os olhos da partida. Avisos de microfone têm a menor duração e o menor pico. Chamadas usam gestos separados por pausas, com o silêncio já incorporado ao arquivo.

Todos os WAV em [sounds/](sounds/) são PCM linear de 16 bits, mono, 48 kHz. Use a chave de [events.json](sounds/events.json) seguida de `.wav`. Os picos já estão aplicados. Não normalize cada arquivo ao carregar.

| Evento | Duração | Pico dBFS | RMS dBFS¹ | Intenção |
| --- | ---: | ---: | ---: | --- |
| message | 440 ms | −12 | −24,5 | Duas notas rápidas para mensagem fora da conversa em foco |
| incoming-call | 4000 ms | −9 | −24,2 | Dois gestos e uma pausa. Repetir até atender, recusar ou encerrar |
| calling | 3200 ms | −16 | −33,8 | Duplo toque suave. Repetir enquanto aguarda |
| join-room | 625 ms | −14 | −28,4 | Salto para cima quando alguém chega |
| leave-room | 690 ms | −14 | −25,0 | Queda mais longa na saída |
| microphone-on | 210 ms | −17 | −29,8 | Confirmação local ascendente |
| microphone-off | 245 ms | −17 | −28,5 | Confirmação local descendente |
| share-started | 860 ms | −13 | −29,4 | Abertura em três ataques |
| share-ended | 905 ms | −13 | −25,9 | Descida com cauda grave |
| deafened | 340 ms | −16 | −29,9 | Silenciar o áudio da chamada |
| undeafened | 325 ms | −16 | −29,4 | Voltar a ouvir a chamada |
| disconnected | 570 ms | −13 | −29,6 | Avisar sobre a queda da conexão |

¹ RMS sobre o arquivo completo, incluindo pausas. Medições digitais de amostras, sem avaliação auditiva. Os doze arquivos têm amostras inicial e final em zero e picos de amostra abaixo de 0 dBFS.

- Disparar apenas na mudança efetiva. Evitar sons de entrada em massa ao restaurar uma sessão, mensagens sincronizadas antigas e duplicação entre notificação do sistema e cliente.
- Tocar cada evento uma vez, exceto os dois marcados para repetição. Interromper a repetição com rampa de 25 ms ao mudar de estado. Evitar que o toque recebido e o de espera coincidam.
- Agrupar mensagens por 800 ms e mudanças coletivas de sala por 400 ms. Priorizar chamada, confirmação local e só então atividade de fundo. Preservar o volume relativo dos arquivos em relação à voz.
- Respeitar silêncio do sistema e preferências de conversa, evento e dispositivo. Prévia das configurações toca uma única vez. Manter sinal visual equivalente para todos os eventos.

## Conferência antes de integrar

Reproduza a sequência 03 → 04 → 05 → 06 com quatro participantes nas duas aparências. Alterne idioma, reduza a janela, envie uma mensagem longa e interrompa apenas a visualização. Do lado de quem transmite, compare 07 e 26, feche a janela transmitida e confira o retorno à voz da prancha 25. Repita com teclado, movimento reduzido e som desligado. As pranchas descrevem o comportamento pretendido. A validação com contas, dispositivos, captura e áudio reais pertence à implementação.
