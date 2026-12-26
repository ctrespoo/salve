# Salve

Salve é o nome de trabalho de um aplicativo de comunicação para o dia a dia e para comunidades de amigos. A proposta é reunir a simplicidade de trocar mensagens e ligar para alguém, como no WhatsApp, com a organização em canais e a convivência em salas de voz do Discord. É um projeto pessoal, sem objetivo de venda.

O diferencial é **compartilhar a tela durante uma conversa em grupo**, especialmente para jogar, acompanhar a partida de um amigo ou mostrar algo no computador. Esse é o primeiro recurso a validar com pessoas reais.

## A experiência que queremos oferecer

Ian conversa com uma amiga em particular e combina de jogar à noite. Mais tarde, ele entra na sala de voz da comunidade dos amigos e vê quem já está lá. Uma pessoa começa a transmitir a janela do jogo. Ian escolhe assistir, continua conversando por voz e manda uma mensagem no canal do grupo. Quando a transmissão acaba, a conversa continua. No dia seguinte, a mesma sala está disponível para outro encontro.

Quem só quer mandar mensagens e fazer ligações também deve conseguir usar o Salve sem criar ou entrar em uma comunidade. A mesma conta serve para as duas experiências.

## Funcionalidades do produto

### Conversas do dia a dia

- Encontrar uma pessoa pelo identificador Matrix, iniciar uma conversa privada e criar grupos simples por convite.
- Enviar e receber texto, mensagens de voz, imagens, vídeos e arquivos. Informar quando o provedor limitar um envio.
- Responder a mensagens específicas, reagir, editar e apagar mensagens próprias conforme as permissões da sala.
- Fazer e receber chamadas de voz e vídeo, individuais e em grupo.
- Retomar conversas em outros dispositivos, com sincronização do histórico disponível e recuperação das chaves de conversas criptografadas.

### Comunidades e canais

- Criar comunidades, convidar pessoas e organizar canais por assunto ou categoria. Uma comunidade pode ter, por exemplo, avisos, conversa geral, clipes e salas de voz para jogos.
- Permitir que responsáveis configurem nomes, acesso e permissões. Deve ser possível restringir a entrada em um canal, reservar a publicação de avisos aos administradores e delegar a moderação.
- Permitir que moderadores removam mensagens e membros ou apliquem banimentos dentro de sua autoridade.
- Manter salas de voz disponíveis mesmo quando vazias. Os membros autorizados podem saber quem está em uma chamada e entrar ou sair sem que alguém precise ligar para todo o grupo.

### Voz, vídeo e compartilhamento de tela

- Permitir que cada participante controle o próprio microfone e a câmera e saia da chamada de forma independente.
- No computador, permitir que a pessoa escolha uma tela ou janela, confira o que está transmitindo e encerre o compartilhamento sem desligar a chamada.
- Permitir que os demais participantes identifiquem quem transmite e escolham assistir mantendo a conversa por voz.
- Priorizar a transmissão do áudio do jogo junto com o microfone. Quando o sistema ou o dispositivo não permitir essa combinação, informar a limitação antes de transmitir e oferecer o compartilhamento sem áudio do jogo.
- Se a captura for recusada, a janela for fechada ou a transmissão falhar, preservar a chamada sempre que possível. Nunca iniciar ou retomar a captura sem consentimento.

## Como o produto usa o Matrix

O Salve será um cliente da rede aberta e federada Matrix. Cada pessoa usa uma conta em um provedor Matrix, também chamado de *homeserver*. O provedor da conta é diferente da comunidade que a pessoa cria com os amigos. Criar uma comunidade não exige instalar um servidor.

- **Liberdade de provedor.** Aceitar contas existentes e permitir cadastro conforme o fluxo do provedor escolhido. O matrix.org é uma opção inicial. Aceitar outros servidores compatíveis desde a primeira versão, inclusive um servidor próprio no futuro. Não exigir telefone por iniciativa do Salve.
- **Federação.** Pessoas de provedores diferentes devem poder conversar e participar das mesmas salas quando as políticas dos servidores permitirem. Preservar a compatibilidade com outros clientes Matrix nas funções padronizadas.
- **Organização.** Representar comunidades com Matrix Spaces e conversas e canais com salas Matrix. Usar as permissões reais de cada sala. Não presumir que cargos ou permissões de uma comunidade sejam herdados automaticamente por todos os canais.
- **Privacidade.** Priorizar criptografia de ponta a ponta por padrão nas conversas privadas. Informar o estado real da proteção das conversas e chamadas. Prever verificação de dispositivos e recuperação de acesso ao histórico.
- **Chamadas.** Avaliar MatrixRTC com infraestrutura de mídia compatível disponibilizada pelo provedor. Verificar separadamente suporte a chamadas, vídeo e transmissão de tela. Quando um recurso estiver indisponível, explicar o motivo conhecido e manter as mensagens funcionando.

O objetivo inicial é funcionar sem operar infraestrutura própria. Os provedores podem impor condições de cadastro, limites de mídia e restrições de chamadas. Se necessário, o projeto poderá hospedar serviços de mensagens e chamadas no futuro. Isso não deve obrigar os usuários existentes a mudar de conta. Mudar o domínio de uma conta altera seu identificador Matrix, portanto não se deve prometer migração automática de identidade ou histórico.

## Primeira entrega proposta

Começar pelo computador, com Windows como primeiro alvo de teste. Antes de ampliar o produto, validar o percurso completo com contas reais, sem depender de dados simulados.

1. Conectar três ou quatro pessoas, inicialmente pelo matrix.org. Repetir o teste com pelo menos uma conta de outro provedor federado compatível.
2. Criar uma comunidade com um canal de texto e uma sala de voz. Convidar os participantes, trocar mensagens e confirmar que uma pessoa sem permissão não consegue entrar em um canal restrito.
3. Entrar na mesma chamada, conversar e testar câmera, microfone e entrada de novos participantes durante a sessão.
4. Transmitir uma janela de jogo para pelo menos duas pessoas. Confirmar se ambas conseguem assistir, ouvir quem fala e continuar conversando. Registrar separadamente se o áudio do jogo chega e se há eco.
5. Encerrar a transmissão, sair e voltar à sala. Confirmar que a chamada dos demais continua e que a captura não reinicia sozinha.
6. Repetir em conexões brasileiras diferentes. Registrar atraso percebido, legibilidade em movimento, travamentos, qualidade da voz e limitações de cada combinação de provedor e dispositivo.

O teste decisivo é conseguir assistir à partida e conversar ao mesmo tempo. Se isso falhar, identificar se a causa está no cliente, na captura do sistema, na rede ou no serviço de chamadas antes de ampliar o escopo. Resolução, taxa de quadros, duração e número máximo de espectadores devem ser definidos a partir dos testes.

## Evolução e decisões em aberto

Depois da validação, completar as conversas do dia a dia, a administração das comunidades e o suporte a vários dispositivos. Para Android e iOS, incluir o recebimento de chamadas e notificações com a tela bloqueada e avaliar a necessidade de serviços adicionais.

O nome definitivo, as tecnologias do cliente, a licença, os provedores recomendados e eventuais metas de desempenho continuam em aberto. As referências ao WhatsApp e ao Discord descrevem usos desejados. A primeira versão não precisa se conectar às redes desses aplicativos, reproduzir todos os seus recursos ou implementar um servidor Matrix próprio.
