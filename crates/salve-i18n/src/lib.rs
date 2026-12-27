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
    pin: "Fixar mensagem", "Pin message";
    unpin: "Desafixar mensagem", "Unpin message";
    pins: "Fixadas", "Pinned messages";
    forward: "Encaminhar", "Forward";
    copy_link: "Copiar link", "Copy link";
    report: "Denunciar", "Report";
    report_reason: "Motivo da denúncia", "Report reason";
    glyph_missing: "Outros emojis por nome", "More emoji by name";
    report_hint: "Descreva o que aconteceu para a equipe do servidor.", "Describe what happened to the server team.";
    mark_unread: "Marcar como não lida", "Mark unread";
    mark_read: "Marcar como lida", "Mark read";
    reactions: "Reações", "Reactions";
    readers: "Lida por", "Read by";
    favourite: "Favoritar", "Add to favourites";
    unfavourite: "Remover dos favoritos", "Remove from favourites";
    draft: "Rascunho", "Draft";
    profile_help: "Seu nome aparece nas conversas, nas chamadas e na lista de membros.", "Your name appears in chats, calls and member lists.";
    alerts_help: "Receba avisos de mensagens e ligações quando o Salve estiver em segundo plano.", "Get alerts for messages and calls when Salve is in the background.";
    alert_rooms: "Nos ajustes de cada conversa, escolha entre todas as mensagens, só menções ou nenhuma notificação.", "In each chat’s settings, choose all messages, mentions only or no notifications.";
    switch_context: "Salve ou desfaça as alterações para continuar.", "Save or reset your changes to continue.";
    identity: "Identidade", "Identity";
    identity_help: "É assim que as pessoas reconhecem este espaço na lista e nos convites.", "This is how people recognize this space in their list and invitations.";
    about_topic: "O assunto aparece no início da conversa. Apresente o espaço em poucas palavras.", "The topic appears at the start of the chat. Describe this space in a few words.";
    space_topic: "A descrição aparece no convite para a comunidade.", "This description appears on the community invitation.";
    pending_changes: "Alterações não salvas", "Unsaved changes";
    revert: "Desfazer", "Reset";
    discard_changes: "Descartar alterações?", "Discard changes?";
    permission_hint: "Só quem pode gerenciar este espaço consegue mudar estas opções.", "Only people who manage this space can change these options.";
    who_can_join: "Quem pode entrar", "Who can join";
    local_access: "Quem já participa da comunidade pode entrar.", "Anyone in the community can join.";
    private_access: "Cada pessoa precisa receber um convite para entrar.", "Each person needs an invitation to join.";
    open_access: "Qualquer pessoa pode encontrar e entrar sem convite.", "Anyone can discover and join without an invitation.";
    history_help: "Até onde novos participantes podem ler as mensagens.", "How far back new members can read messages.";
    notify_scope: "Sua escolha só afeta as suas notificações nesta conversa.", "This only changes your own notifications in this chat.";
    notify_all: "Receba um aviso a cada mensagem.", "Get notified for every message.";
    notify_mentions: "Receba avisos quando alguém mencionar você.", "Get notified when someone mentions you.";
    notify_none: "As mensagens continuam chegando, sem alertas.", "Messages still arrive without alerts.";
    bans: "Banimentos", "Bans";
    clear_query: "Limpar busca", "Clear search";
    moderation: "Cargos e moderação", "Roles and moderation";
    manage_members: "Consulte a lista, altere cargos e gerencie banimentos.", "Browse members, assign roles and manage bans.";
    mute_channels: "Silenciar canais", "Mute channels";
    unmute_channels: "Reativar canais", "Unmute channels";
    dm_start: "Aqui começa sua conversa com {}.", "This is the start of your chat with {}.";
    copied: "Copiado", "Copied";
    selected_count: "{} selecionadas", "{} selected";
    reset_zoom: "Redefinir zoom", "Reset zoom";
    history: "Histórico", "History";
    everyone: "Todos", "Everyone";
    since_join: "Desde a entrada", "Since joining";
    since_invite: "Desde o convite", "Since invitation";
    anyone: "Público, mesmo sem entrar", "Public, even without joining";
    everything: "Tudo para participantes", "All history for members";
    mentions: "Só menções", "Mentions only";
    ignore: "Ignorar pessoa", "Ignore user";
    unignore: "Voltar a receber mensagens", "Unignore user";
    ignored: "Pessoas ignoradas", "Ignored people";
    encrypt: "Ativar criptografia", "Enable encryption";
    irreversible: "As próximas mensagens terão criptografia de ponta a ponta. Depois de ativar, não será possível desativar.", "Future messages will be end-to-end encrypted. This cannot be undone.";
    plain: "Sem criptografia de ponta a ponta", "No end-to-end encryption";
    public_hint: "Esta sala é pública. Evite compartilhar informações pessoais.", "This room is public. Avoid sharing personal information.";
    private_hint: "O servidor pode ler as mensagens desta conversa.", "The server can read messages in this chat.";
    ask_admin: "Só quem tem permissão pode ativar a criptografia. Fale com a administração.", "Only people with permission can enable encryption. Ask an administrator.";
    results: "Resultados", "Results";
    load_more: "Mais resultados", "More results";
    latest: "Voltar ao presente", "Jump to present";
    newer: "Carregar seguintes", "Load newer";
    switcher: "Ir para…", "Jump to…";
    shared: "Em comum", "In common";
    more_people: "e mais {}", "and {} more";
    joined_many: "{} entraram", "{} joined";
    left_many: "{} saíram", "{} left";
    declined_invite: "{} recusou o convite", "{} declined the invitation";
    unbanned: "{} desfez o banimento de", "{} unbanned";
    changed_avatar: "{} mudou a imagem da sala", "{} changed the room picture";
    changed_settings: "{} alterou os ajustes", "{} changed the settings";
    changed_pins: "{} atualizou as mensagens fixadas", "{} updated the pinned messages";
    created_named: "{} criou a sala “{name}”", "{} created the room “{name}”";
    changed_picture: "{} mudou a foto de perfil", "{} changed their profile picture";
    partial_space: "Comunidade “{}” criada. Canais que faltaram: {channel}.", "Created “{}”. Missing channels: {channel}.";
    server_down: "O servidor está indisponível. Tente de novo em instantes.", "The server is unavailable. Try again shortly.";
    retry_automatic: "O servidor não respondeu. Sua mensagem está na fila e o Salve vai tentar de novo automaticamente.", "The server didn’t respond. Your message is queued and Salve will retry automatically.";
    retry_now: "Tentar agora", "Retry now";
    syncing_channels: "Sincronizando canais…", "Syncing channels…";
    waiting_short: "Aguardando servidor…", "Waiting for server…";
    queued_server: "Na fila · Aguardando o servidor", "Queued · Waiting for the server";
    finalizing: "Finalizando envio…", "Finishing upload…";
    single_selected: "1 selecionada", "1 selected";
    delete_failed: "Não foi possível apagar a mensagem. Ela continua visível.", "Couldn’t delete the message. It’s still visible.";
    edit_failed: "A edição não foi salva.", "Your edit wasn’t saved.";
    reaction_failed: "A alteração na reação não foi salva.", "Your reaction change wasn’t saved.";
    forward_failed: "Não foi possível concluir o encaminhamento.", "Couldn’t finish forwarding.";
    waiting_server: "Aguardando confirmação do servidor…", "Waiting for server confirmation…";
    server_reconnect: "O servidor não respondeu. Tentando reconectar…", "The server didn’t respond. Reconnecting…";
    waiting_peer: "Carregando participante…", "Loading participant…";
    no_messages: "Ainda sem mensagens", "No messages yet";
    call_moved: "Chamada em outra janela", "Call in another window";
    moved_detail: "Este aparelho entrou na chamada em outra janela. Continue por lá.", "This device joined the call in another window. Continue there.";
    activity_count: "{} atualizações", "{} updates";
    resume: "Continuar gravando", "Resume recording";
    recording: "Gravação de áudio", "Voice recording";
    recent: "Recentes", "Recent";
    faces: "Carinhas", "Smileys";
    people_label: "Pessoas", "People";
    animals: "Natureza", "Nature";
    food: "Comida", "Food";
    travel: "Viagens", "Travel";
    games: "Atividades", "Activities";
    objects: "Objetos", "Objects";
    symbols: "Símbolos", "Symbols";
    flags: "Bandeiras", "Flags";
    tone: "Tom de pele", "Skin tone";
    refresh_devices: "Atualizar lista de dispositivos", "Refresh device list";
    searching_history: "Buscando nas mensagens anteriores…", "Searching older messages…";
    no_pins: "Ainda não há mensagens fixadas nesta conversa.", "No messages have been pinned in this chat yet.";
    pinned_message: "Fixada", "Pinned";
    no_readers: "Ainda não há confirmações de leitura.", "No read receipts yet.";
    short_device: "Outro aparelho", "Other device";
    echo_hint: "O som do seu outro aparelho está desligado para evitar eco.", "Your other device is muted here to prevent echo.";
    other_device: "Seu outro aparelho", "Your other device";
    call_failed: "Falha na chamada", "Call failed";
    disconnected: "Conexão perdida", "Disconnected";
    muted_room: "Silenciada", "Muted";
    record_failed: "Não foi possível enviar o áudio.", "Couldn’t send voice message.";
    minimize: "Minimizar", "Minimise";
    maximize: "Maximizar", "Maximise";
    restore_window: "Restaurar janela", "Restore window";
    speed: "Velocidade", "Speed";
    manage_room: "Editar sala", "Edit room";
    mention: "Mencionar", "Mention";
    collapse: "Recolher", "Collapse";
    expand: "Expandir", "Expand";
    go_to: "Ir para a mensagem", "Go to message";
    sending_to: "Enviar para", "Send to";
    files: "Arquivos", "Files";
    select_file: "Adicionar arquivo", "Add file";
    beginning: "Este é o início da conversa.", "This is the beginning of the conversation.";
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
    find_in_room: "Digite uma palavra ou frase desta conversa e pressione Enter.", "Type a word or phrase from this chat and press Enter.";
    no_encryption: "Sem criptografia", "Not encrypted";
    search_help: "Procure pelo nome ou peça o endereço Matrix da pessoa. Ele se parece com @ana:matrix.org.", "Search by name or ask for their Matrix ID. It looks like @ana:matrix.org.";
    space_invite: "Convite para uma comunidade", "Community invitation";
    join_space: "Entrar na comunidade", "Join community";
    invited_by: "{} convidou você", "{} invited you";
    one_member: "1 participante", "1 member";
    pending_members: "Convidados", "Invited";
    add_photo: "Adicionar foto", "Add photo";
    forwarded: "Mensagem encaminhada", "Message forwarded";
    join_voice: "Entrar na chamada", "Join call";
    leave_voice: "Sair da chamada", "Leave call";
    leave_channel: "Sair deste canal da comunidade", "Leave this community channel";
    missed: "Chamada perdida", "Missed call";
    invite_dm: "Aceite para começar a conversar em particular.", "Accept to start a private chat.";
    invite_group: "Aceite para entrar no grupo e participar da conversa.", "Accept to join the group and chat.";
    no_channels: "Esta comunidade ainda não tem canais.", "This community has no channels yet.";
    choose_channel: "Escolha um canal para começar.", "Select a channel to get started.";
    cut: "Recortar", "Cut";
    paste: "Colar", "Paste";
    select_all: "Selecionar tudo", "Select all";
    open_link: "Abrir link", "Open link";
    copy_address: "Copiar endereço do link", "Copy link address";
    drop_files: "Solte para anexar", "Drop to attach";
    in_group: "Chamada em {}", "Call in {}";
    device_number: "{} · aparelho", "{} · device";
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
    and_names: " e ", " and ";
    licenses: "Licenças", "Licenses";
    person_profile: "Perfil", "Profile";
    people_volume: "O volume vale para os aparelhos desta pessoa.", "Volume applies to this person's devices.";
    more_notice: "Ver detalhes", "Show details";
    rename_detail: "{} mudou o nome de exibição para", "{} changed their display name to";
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
    voice_wait: "Entrando na voz…", "Joining voice…";
    voice_silent: "Ninguém ouve você ainda", "Nobody can hear you yet";
    voice_muted: "Microfone desligado", "Microphone off";
    mic_wait: "Aguardando o microfone…", "Waiting for microphone…";
    voice_ready: "Voz conectada · Microfone ativo", "Connected · Microphone live";
    voice_starting: "Ativando…", "Starting…";
    leaving_live: "Saindo da voz… O microfone ainda pode estar ativo.", "Leaving voice… Your microphone may still be live.";
    syncing_new: "Tudo certo! Sincronizando com o servidor…", "Done! Syncing with the server…";
    voice_off: "Sem áudio", "No audio";
    sending_file: "Enviando arquivo…", "Sending file…";
    saving_changes: "Salvando alterações…", "Saving changes…";
    submitting: "Aguardando confirmação…", "Waiting for confirmation…";
    changes_saved: "Alterações salvas", "Changes saved";
    opening_chat: "Abrindo conversa…", "Opening chat…";
    joining_room: "Entrando…", "Joining…";
    leaving_room: "Saindo…", "Leaving…";
    sending_invites: "Enviando convites…", "Sending invites…";
    creating_group: "Criando grupo…", "Creating group…";
    creating_space: "Criando comunidade…", "Creating community…";
    creating_channel: "Criando canal…", "Creating channel…";
    creating_category: "Criando categoria…", "Creating category…";
    searching_now: "Buscando…", "Searching…";
    sending_reaction: "Atualizando reação…", "Updating reaction…";
    editing_now: "Salvando edição…", "Saving edit…";
    deleting_now: "Apagando mensagem…", "Deleting message…";
    pinning_now: "Atualizando fixadas…", "Updating pins…";
    forwarding_now: "Encaminhando…", "Forwarding…";
    securing_now: "Ativando criptografia…", "Enabling encryption…";
    photo_now: "Atualizando foto…", "Updating photo…";
    queued_offline: "Na fila · Sem internet", "Queued · Offline";
    moderation_now: "Atualizando membros…", "Updating members…";
    leave_voice_now: "Saindo da voz…", "Leaving voice…";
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
    share_starting: "Iniciando transmissão…", "Starting screen share…";
    share_wait: "Ninguém vê sua tela ainda.", "No one can see your screen yet.";
    share_paused: "Transmissão interrompida", "Screen share interrupted";
    share_hidden: "Ninguém vê sua tela. Tentando retomar a transmissão…", "No one can see your screen. Trying to resume sharing…";
    share_call_failed: "A conexão caiu e sua transmissão foi encerrada. Ao voltar, inicie a transmissão de novo.", "The connection dropped and your screen share ended. Share again after reconnecting.";
    share_ended: "Fim da transmissão", "Sharing stopped";
    share_lost: "Sua transmissão foi encerrada após a queda da conexão. Transmita de novo para compartilhar a tela.", "Your screen share ended when the connection dropped. Share again to restart it.";
    share_loading: "Carregando transmissão…", "Loading stream…";
    share_slow: "Ainda aguardando a imagem…", "Still waiting for video…";
    no_confirmation: "O servidor não confirmou a alteração.", "The server didn’t confirm the change.";
    request_refused: "O servidor recusou o pedido.", "The server declined the request.";
    still_waiting: "O servidor ainda não confirmou. Aguardando resposta…", "Still waiting for confirmation from the server…";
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
