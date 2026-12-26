//! Catálogo fechado. Cada entrada exige os dois textos na compilação.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Portuguese,
    English,
}

macro_rules! catalog {
    ($($id:ident: $pt:literal, $en:literal;)*) => {
        /// Textos imutáveis do idioma ativo.
        pub struct Texts { $(pub $id: &'static str,)* }
        const PT: Texts = Texts { $($id: $pt,)* };
        const EN: Texts = Texts { $($id: $en,)* };
        const _: () = { $(assert!(!$pt.is_empty() && !$en.is_empty());)* };
        #[test]
        fn placeholders_match() {
            $(assert_eq!($pt.matches("{}").count(),$en.matches("{}").count(), stringify!($id));)*
        }
    }
}

impl Language {
    /// Catálogo completo sem consulta por chave ou idioma de reserva.
    pub fn texts(self) -> &'static Texts {
        match self {
            Self::Portuguese => &PT,
            Self::English => &EN,
        }
    }
    /// Nome nativo para o seletor de idioma.
    pub fn name(self) -> &'static str {
        match self {
            Self::Portuguese => "Português (Brasil)",
            Self::English => "English",
        }
    }
}

catalog! {
    splash_check: "Procurando atualizações…", "Checking for updates…";
    splash_download: "Baixando atualização…", "Downloading update…";
    splash_restart: "Reiniciando o Salve…", "Restarting Salve…";
    user_hint: "ana ou @ana:{}", "ana or @ana:{}";
    language_hint: "Menus, avisos e botões", "Menus, alerts and buttons";
    scale_hint: "Texto das mensagens e respostas", "Message and reply text";
    motion_hint: "Desativa animações de entrada e transições.", "Turns off entrance animations and transitions.";
    smaller: "Diminuir texto", "Decrease text size";
    larger: "Aumentar texto", "Increase text size";
    load_lost: "A conexão caiu antes de carregar a conversa. Suas mensagens não foram apagadas. Verifique a internet e tente de novo.", "The connection dropped before the chat loaded. Your messages weren’t deleted. Check your connection and try again.";
    forgot: "Esqueci a senha", "Forgot password?";
    password_help: "Redefina a senha no site do seu provedor Matrix. A chave de recuperação do histórico não substitui a senha.", "Reset your password on your Matrix provider’s website. Your history recovery key can’t replace your password.";
    log_instead: "Usar o navegador", "Use the browser";
    no_history: "Ainda não há mensagens aqui.", "No messages here yet.";
    no_audio: "O áudio desta transmissão não está disponível.", "Audio isn’t available for this stream.";
    stream_ended: "A transmissão acabou. Você continua na chamada.", "Sharing stopped. You’re still in the call.";
    watch_hint: "{} está transmitindo", "{} is sharing";
    welcome: "Que bom te ver!", "Good to see you!";
    intro: "Entre com sua conta Matrix para continuar.", "Sign in with your Matrix account to continue.";
    download: "Baixar para Windows", "Download for Windows";
    provider: "Provedor Matrix", "Matrix provider";
    choose_provider: "Escolha o provedor", "Choose your provider";
    server_hint: "É onde você criou sua conta Matrix.", "It’s where you created your Matrix account.";
    domain: "Endereço do provedor", "Provider address";
    domain_hint: "Use a parte depois de “:” no seu identificador Matrix.", "Use the part after “:” in your Matrix ID.";
    next: "Continuar", "Continue";
    username: "Usuário", "Username";
    password: "Senha", "Password";
    token: "Código de cadastro", "Registration token";
    sign_in: "Entrar", "Sign in";
    browser: "Entrar pelo navegador", "Sign in with your browser";
    or: "ou", "or";
    new_here: "Ainda não tem uma conta?", "New to Salve?";
    register: "Criar conta", "Create account";
    register_hint: "O cadastro é feito com o provedor escolhido.", "Registration is handled by your selected provider.";
    external: "Vamos abrir o cadastro no navegador. Depois de criar sua conta, volte ao Salve para entrar.", "Create your account in your browser, then return to Salve to sign in.";
    open_registration: "Abrir cadastro", "Open registration";
    waiting: "Continue no navegador", "Continue in your browser";
    authorize: "Aguardando autorização…", "Waiting for authorization…";
    browser_hint: "Abra a página do seu provedor para autorizar a entrada e volte ao Salve.", "Open your provider’s page to sign in, then return to Salve.";
    open_browser: "Abrir no navegador", "Open in browser";
    saved_key: "Já guardei a chave", "I saved the key";
    new_line: "Quebrar linha", "New line";
    wait_seconds: "Aguarde {} s antes de tentar novamente.", "Wait {} s before trying again.";
    leave_update: "Saia da chamada para instalar a atualização.", "Leave the call to install the update.";
    restore_failed: "Ver rascunho não enviado", "View unsent draft";
    search_help: "Procure pelo nome ou peça o endereço Matrix da pessoa. Ele se parece com @ana:matrix.org.", "Search by name or ask for their Matrix ID. It looks like @ana:matrix.org.";
    space_invite: "Convite para uma comunidade", "Community invitation";
    join_space: "Entrar na comunidade", "Join community";
    invited_by: "{} convidou você", "{} invited you";
    community_count: "{} participantes", "{} members";
    old_messages: "Quer ler as mensagens anteriores?", "Want to read earlier messages?";
    unlock_help: "Este aparelho ainda não consegue ler parte do histórico. Confirme que é você em outro aparelho ou use sua chave de recuperação.", "This device can’t read some of your history yet. Confirm it’s you on another device or use your recovery key.";
    verify_elsewhere: "Confirmar em outro aparelho", "Confirm on another device";
    use_key: "Usar chave de recuperação", "Use recovery key";
    hidden_history: "Histórico protegido", "Protected history";
    activity: "Ver atividade da sala", "View room activity";
    less_activity: "Ocultar atividade", "Hide activity";
    welcome_room: "Este é o começo de {}", "This is the start of {}";
    first_message: "Que tal puxar conversa?", "Say hello to get started.";
    media_failed: "Não foi possível abrir a imagem.", "Couldn’t open the image.";
    reopen: "Abrir de novo", "Open again";
    cancel: "Cancelar", "Cancel";
    close: "Fechar", "Close";
    back: "Voltar", "Back";
    save: "Salvar", "Save";
    copy: "Copiar", "Copy";
    confirm: "Confirmar", "Confirm";
    retry: "Tentar de novo", "Try again";
    search: "Buscar", "Search";
    loading: "Carregando…", "Loading…";
    sync: "Sincronizando conversas…", "Syncing chats…";
    connecting: "Conectando…", "Connecting…";
    reconnecting: "Reconectando…", "Reconnecting…";
    offline: "Sem conexão", "Offline";
    offline_hint: "As mensagens na fila serão enviadas quando a conexão voltar.", "Queued messages will be sent when you reconnect.";
    load_failed: "Não foi possível carregar a conversa", "Couldn’t load this chat";
    first: "Dê o primeiro salve", "Say hello";
    first_hint: "Procure alguém pelo identificador Matrix ou reúna seus amigos em um grupo.", "Look up a Matrix ID or bring your friends together in a group.";
    chats: "Conversas", "Chats";
    new_chat: "Nova conversa", "New chat";
    find_chat: "Buscar conversas", "Search chats";
    all: "Todas", "All";
    unread: "Não lidas", "Unread";
    groups: "Grupos", "Groups";
    group: "Criar grupo", "Create group";
    group_name: "Nome do grupo", "Group name";
    gather: "Reúna pessoas de qualquer provedor Matrix.", "Bring together people from any Matrix provider.";
    find_people: "Buscar por nome ou identificador", "Search by name or ID";
    invites: "Convites", "Invites";
    invite: "Convidar", "Invite";
    invite_people: "Convidar pessoas", "Invite people";
    invite_link: "Criar link de convite", "Create invite link";
    create: "Criar", "Create";
    community: "Comunidade", "Community";
    new_community: "Criar comunidade", "Create community";
    join_by: "Entrar com link ou endereço", "Join by link or address";
    defaults: "Criar canais iniciais", "Create default channels";
    category: "Categoria", "Category";
    channel: "Canal", "Channel";
    new_channel: "Criar canal", "Create channel";
    new_category: "Criar categoria", "Create category";
    channels: "Canais de texto", "Text channels";
    voices: "Salas de voz", "Voice rooms";
    announcements: "Avisos", "Announcements";
    only_admin: "Somente responsáveis podem publicar.", "Only admins can post.";
    text: "Texto", "Text";
    voice: "Voz", "Voice";
    invite_only: "Só por convite", "Invite only";
    public: "Público", "Public";
    restricted: "Este canal exige convite.", "This channel requires an invitation.";
    name: "Nome", "Name";
    topic: "Assunto", "Topic";
    access: "Acesso", "Access";
    members: "Membros", "Members";
    who: "Quem está em {}", "People in {}";
    community_scope: "A ação vale para a comunidade e os canais em que você tem permissão.", "This applies to the community and the channels you can manage.";
    kick_space: "Remover da comunidade", "Remove from community";
    ban_space: "Banir da comunidade", "Ban from community";
    leave_space: "Sair da comunidade", "Leave community";
    conversation: "Conversa", "Conversation";
    unnamed_device: "Aparelho sem nome", "Unnamed device";
    this_device: "Este aparelho", "This device";
    unreadable_session: "Não foi possível ler sua sessão salva. Entre de novo para continuar.", "We couldn’t read your saved session. Sign in again to continue.";
    declined_call: "Chamada recusada", "Call declined";
    unanswered_call: "Ninguém atendeu", "No answer";
    camera_wait: "Conectando câmera…", "Connecting camera…";
    camera_stalled: "Sem imagem da câmera", "No camera feed";
    restart_camera: "Desligue e ligue a câmera de novo.", "Turn your camera off and back on.";
    per_room: "As permissões abaixo valem só para esta sala.", "These permissions apply only to this room.";
    room_settings: "Ajustes da sala", "Room settings";
    community_settings: "Ajustes da comunidade", "Community settings";
    mute: "Silenciar notificações", "Mute notifications";
    unmute: "Ativar notificações", "Unmute notifications";
    leave_room: "Sair da sala", "Leave room";
    join: "Entrar na sala", "Join room";
    invited: "Convite", "Invitation";
    accept: "Aceitar", "Accept";
    decline: "Recusar", "Decline";
    moderate: "Moderar em {}", "Moderate in {}";
    member: "Participante", "Member";
    mod_role: "Moderação", "Moderator";
    admin: "Administração", "Admin";
    roles: "Todos os cargos", "All roles";
    kick: "Remover da sala", "Remove from room";
    ban: "Banir da sala", "Ban from room";
    unban: "Desfazer banimento", "Lift ban";
    banned: "Banido", "Banned";
    reason: "Motivo (opcional)", "Reason (optional)";
    role: "Alterar cargo", "Change role";
    more: "Mais opções", "More options";
    none: "Nenhum resultado", "No results";
    today: "Hoje", "Today";
    yesterday: "Ontem", "Yesterday";
    online: "Online", "Online";
    away: "Ausente", "Away";
    absent: "Desconectado", "Offline";
    you: "Você", "You";
    new_messages: "Novas mensagens", "New messages";
    older: "Carregar anteriores", "Load earlier messages";
    message: "Mensagem", "Message";
    compose: "Escreva uma mensagem", "Write a message";
    in_room: "Mensagem em {}", "Message in {}";
    typing: "{} está digitando…", "{} is typing…";
    send: "Enviar", "Send";
    attach: "Anexar arquivo", "Attach file";
    record: "Gravar áudio", "Record voice message";
    emoji: "Adicionar emoji", "Add emoji";
    react: "Reagir", "React";
    reply: "Responder", "Reply";
    edit: "Editar", "Edit";
    edited: "editada", "edited";
    delete: "Apagar mensagem", "Delete message";
    discard: "Descartar", "Discard";
    deleted: "Mensagem apagada", "Deleted message";
    decrypt: "Mensagem protegida", "Protected message";
    unsupported: "Mensagem não suportada", "Unsupported message";
    queued: "Na fila", "Queued";
    sending: "Enviando", "Sending";
    read: "Lida por {}", "Read by {}";
    play: "Reproduzir", "Play";
    pause: "Pausar", "Pause";
    photo: "Foto", "Photo";
    called: "Chamada", "Call";
    video: "Vídeo", "Video";
    file: "Arquivo", "File";
    save_file: "Baixar arquivo", "Download file";
    created: "{} criou a sala", "{} created the room";
    joined: "{} entrou na sala", "{} joined the room";
    left: "{} saiu da sala", "{} left the room";
    did_invite: "{} convidou", "{} invited";
    removed: "{} removeu", "{} removed";
    did_ban: "{} baniu", "{} banned";
    renamed: "{} mudou o nome para", "{} renamed the room to";
    changed: "{} mudou o assunto para", "{} changed the topic to";
    secured: "{} ativou a criptografia", "{} enabled encryption";
    started: "{} iniciou uma chamada", "{} started a call";
    profile_changed: "{} atualizou o perfil", "{} updated their profile";
    settings: "Configurações", "Settings";
    account: "Conta", "Account";
    application: "Aplicativo", "Application";
    profile: "Meu perfil", "My profile";
    avatar: "Alterar foto", "Change picture";
    remove_avatar: "Remover foto", "Remove picture";
    manage: "Gerenciar conta", "Manage account";
    security: "Segurança e dispositivos", "Security and devices";
    notifications: "Notificações", "Notifications";
    appearance: "Aparência e idioma", "Appearance and language";
    preference: "Como você prefere usar o Salve?", "How do you like to use Salve?";
    local: "Suas escolhas valem para este dispositivo.", "Your choices apply to this device.";
    theme: "Tema", "Theme";
    dark: "Escuro", "Dark";
    light: "Claro", "Light";
    system: "Do sistema", "System";
    dark_theme: "Tema escuro", "Dark theme";
    light_theme: "Tema claro", "Light theme";
    language: "Idioma", "Language";
    language_app: "Idioma do aplicativo", "App language";
    reading: "Leitura e movimento", "Reading and motion";
    scale: "Tamanho do texto", "Text size";
    motion: "Reduzir movimento", "Reduce motion";
    devices: "Voz e vídeo", "Voice and video";
    sounds: "Sons", "Sounds";
    sound_title: "Sons do Salve", "Salve sounds";
    shortcuts: "Atalhos", "Shortcuts";
    about: "Sobre o Salve", "About Salve";
    logout: "Sair da conta", "Sign out";
    update: "Tem atualização do Salve", "Salve update available";
    version: "Versão", "Version";
    notes: "O que mudou", "What’s new";
    later: "Mais tarde", "Later";
    restart: "Atualizar e reiniciar", "Update and restart";
    restart_hint: "O Salve vai reiniciar para concluir a atualização.", "Salve will restart to complete the update.";
    check: "Buscar atualizações", "Check for updates";
    updated: "Você está em dia.", "You’re up to date.";
    downloading: "Baixando", "Downloading";
    verify: "Verificar dispositivo", "Verify device";
    verify_user: "Verificar pessoa", "Verify person";
    verify_this: "Verifique este dispositivo", "Verify this device";
    compare: "Confirme apenas se os valores forem iguais e estiverem na mesma ordem nos dois dispositivos.", "Only confirm if the values match in the same order on both devices.";
    equal: "São iguais", "They match";
    different: "São diferentes", "They don’t match";
    verified: "Verificado", "Verified";
    unverified: "Não verificado", "Unverified";
    waiting_other: "Aguardando confirmação no outro dispositivo…", "Waiting for the other device…";
    recover: "Recuperar chaves", "Recover keys";
    recovery_hint: "Use a chave de recuperação salva ao configurar o backup. Ela é diferente da senha da conta.", "Use the recovery key you saved when setting up backup. It’s different from your account password.";
    recovery_key: "Chave de recuperação", "Recovery key";
    keep_safe: "Guarde esta chave em local seguro. Ela só aparece uma vez. Nunca a envie em uma conversa.", "Store this key safely. It’s shown only once. Never send it in a chat.";
    enable: "Ativar recuperação", "Enable recovery";
    enabled: "Recuperação ativa", "Recovery enabled";
    restore: "Recuperar histórico", "Restore history";
    protected: "Criptografia de ponta a ponta", "End-to-end encrypted";
    unprotected: "Sem criptografia de ponta a ponta", "No end-to-end encryption";
    unknown: "Proteção desconhecida", "Protection unknown";
    call: "Chamada de voz", "Voice call";
    video_call: "Chamada de vídeo", "Video call";
    incoming: "Chamada recebida", "Incoming call";
    calling: "Chamando…", "Calling…";
    answer: "Atender", "Answer";
    leave: "Sair", "Leave";
    connected: "Voz conectada", "Voice connected";
    quality: "Qualidade da conexão", "Connection quality";
    good: "Boa", "Good";
    fair: "Regular", "Fair";
    poor: "Ruim", "Poor";
    mic: "Microfone", "Microphone";
    camera: "Câmera", "Camera";
    speaker: "Saída de som", "Audio output";
    default_device: "Padrão", "Default";
    deafen: "Silenciar chamada", "Deafen";
    listen: "Ouvir chamada", "Undeafen";
    on: "Ligado", "On";
    off: "Desligado", "Off";
    share: "Transmitir", "Share screen";
    sharing: "Transmitindo", "Sharing";
    stream: "Transmissão", "Screen share";
    live: "AO VIVO", "LIVE";
    watch: "Assistir", "Watch";
    watch_join: "Entrar e assistir", "Join and watch";
    screen_of: "Tela de {}", "{}’s screen";
    stop_watch: "Parar de assistir", "Stop watching";
    stop_share: "Parar transmissão", "Stop sharing";
    preview: "Ver prévia", "Preview";
    hide_preview: "Fechar prévia", "Hide preview";
    fullscreen: "Tela cheia", "Full screen";
    chat: "Conversa", "Chat";
    what: "O que você quer transmitir?", "What do you want to share?";
    who_sees: "Quem estiver em {} poderá ver o conteúdo escolhido.", "Everyone in {} will see what you share.";
    windows: "Janelas", "Windows";
    screens: "Telas", "Screens";
    screen_warning: "Tudo nessa tela ficará visível, inclusive notificações.", "Everything on this screen will be visible, including notifications.";
    game: "Áudio do jogo", "Game audio";
    game_none: "Sem áudio do jogo", "No game audio";
    mic_on: "Seu microfone continua ligado.", "Your microphone stays on.";
    mic_off: "Seu microfone continua desligado.", "Your microphone stays off.";
    app_audio: "Incluir o som da janela", "Include window audio";
    system_audio: "Incluir todo o som do computador, exceto o Salve", "Include all computer audio except Salve";
    start: "Iniciar transmissão", "Start sharing";
    silent: "Transmitir sem áudio do jogo", "Share without game audio";
    system_picker: "Escolha a fonte no seletor do sistema e confira as opções de áudio antes de compartilhar.", "Choose a source in the system picker and check audio options before sharing.";
    choose_again: "Escolher outra janela", "Choose another window";
    voice_room: "Sala de voz", "Voice room";
    during_call: "Durante a chamada", "During a call";
    volume: "Volume", "Volume";
    provider_missing: "Provedor não encontrado.", "Provider not found.";
    provider_old: "Este provedor não é compatível com o Salve.", "This provider doesn’t support Salve.";
    wrong_login: "Confira o usuário e a senha.", "Check your username and password.";
    disabled: "Conta desativada.", "Account disabled.";
    taken: "Este nome já está em uso.", "That username is taken.";
    invalid: "Nome de usuário inválido.", "Invalid username.";
    weak: "Escolha uma senha mais forte.", "Choose a stronger password.";
    closed: "Este provedor não aceita cadastros.", "This provider isn’t accepting registrations.";
    bad_token: "Código de cadastro inválido.", "Invalid registration token.";
    expired: "Sua sessão expirou. Entre de novo.", "Your session expired. Sign in again.";
    cancelled: "Operação cancelada.", "Operation cancelled.";
    wait: "Aguarde antes de tentar novamente.", "Wait before trying again.";
    denied: "Você não tem permissão para fazer isso.", "You don’t have permission to do this.";
    missing: "Não encontrado.", "Not found.";
    too_large: "O arquivo excede o limite do provedor.", "File exceeds the provider limit.";
    wrong_key: "Chave de recuperação incorreta.", "Incorrect recovery key.";
    mismatch: "Os valores não conferem. Verificação cancelada.", "Values don’t match. Verification cancelled.";
    no_calls: "O provedor não oferece chamadas.", "Your provider doesn’t support calls.";
    no_mic: "Acesso ao microfone negado.", "Microphone access denied.";
    no_camera: "Acesso à câmera negado.", "Camera access denied.";
    no_capture: "Captura de tela recusada.", "Screen capture denied.";
    no_device: "Dispositivo não encontrado.", "Device not found.";
    source_closed: "A janela foi fechada", "The window was closed";
    lost: "A conexão caiu. Verifique a internet e tente de novo.", "Connection lost. Check your internet connection and try again.";
    storage: "Não foi possível acessar o armazenamento.", "Couldn’t access storage.";
    unexpected: "Algo deu errado. Tente de novo.", "Something went wrong. Try again.";
    required: "Preencha os campos obrigatórios.", "Complete the required fields.";
}

// Nomes de exibição da tabela m.sas.v1. O serviço fornece a descrição em inglês.
const EMOJI_PT: [(char, &str); 64] = [
    ('🐶', "Cachorro"),
    ('🐱', "Gato"),
    ('🦁', "Leão"),
    ('🐎', "Cavalo"),
    ('🦄', "Unicórnio"),
    ('🐷', "Porco"),
    ('🐘', "Elefante"),
    ('🐰', "Coelho"),
    ('🐼', "Panda"),
    ('🐓', "Galo"),
    ('🐧', "Pinguim"),
    ('🐢', "Tartaruga"),
    ('🐟', "Peixe"),
    ('🐙', "Polvo"),
    ('🦋', "Borboleta"),
    ('🌷', "Tulipa"),
    ('🌳', "Árvore"),
    ('🌵', "Cacto"),
    ('🍄', "Cogumelo"),
    ('🌏', "Globo"),
    ('🌙', "Lua"),
    ('☁', "Nuvem"),
    ('🔥', "Fogo"),
    ('🍌', "Banana"),
    ('🍎', "Maçã"),
    ('🍓', "Morango"),
    ('🌽', "Milho"),
    ('🍕', "Pizza"),
    ('🎂', "Bolo"),
    ('❤', "Coração"),
    ('😀', "Sorriso"),
    ('🤖', "Robô"),
    ('🎩', "Cartola"),
    ('👓', "Óculos"),
    ('🔧', "Chave inglesa"),
    ('🎅', "Papai Noel"),
    ('👍', "Polegar para cima"),
    ('☂', "Guarda-chuva"),
    ('⌛', "Ampulheta"),
    ('⏰', "Despertador"),
    ('🎁', "Presente"),
    ('💡', "Lâmpada"),
    ('📕', "Livro"),
    ('✏', "Lápis"),
    ('📎', "Clipe"),
    ('✂', "Tesoura"),
    ('🔒', "Cadeado"),
    ('🔑', "Chave"),
    ('🔨', "Martelo"),
    ('☎', "Telefone"),
    ('🏁', "Bandeira"),
    ('🚂', "Trem"),
    ('🚲', "Bicicleta"),
    ('✈', "Avião"),
    ('🚀', "Foguete"),
    ('🏆', "Troféu"),
    ('⚽', "Bola"),
    ('🎸', "Guitarra"),
    ('🎺', "Trompete"),
    ('🔔', "Sino"),
    ('⚓', "Âncora"),
    ('🎧', "Fones de ouvido"),
    ('📁', "Pasta"),
    ('📌', "Alfinete"),
];

impl Language {
    /// Mantém o símbolo e a ordem recebidos do Matrix, inclusive em clientes que usam U+FE0F.
    pub fn emoji_name<'a>(self, symbol: &str, english: &'a str) -> &'a str {
        if self == Self::Portuguese
            && let Some(ch) = symbol.chars().next()
            && let Some((_, name)) = EMOJI_PT.iter().find(|(c, _)| *c == ch)
        {
            return name;
        }
        english
    }
}

#[test]
fn all_device_emoji_have_distinct_labels() {
    for (i, &(symbol, name)) in EMOJI_PT.iter().enumerate() {
        assert!(!name.is_empty());
        assert!(!EMOJI_PT[..i].iter().any(|(ch, label)| *ch == symbol || *label == name));
        assert_eq!(Language::Portuguese.emoji_name(&symbol.to_string(), ""), name);
    }
    assert_eq!(Language::Portuguese.emoji_name("❤️", "Heart"), "Coração");
    assert_eq!(Language::English.emoji_name("🐙", "Octopus"), "Octopus");
}
