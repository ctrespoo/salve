use super::flag;

// Only the fictional participants' sample data is translated here.
// Room IDs remain stable across locales and UI strings come from salve-i18n.
pub(super) fn sample(text: &str) -> &str {
    if !flag("en") {
        return text;
    }
    match text {
        "avisos" => "announcements",
        "geral" => "general",
        "clipes" => "clips",
        "rolês" => "meetups",
        "Jogando agora" => "Playing now",
        "Varanda" => "Porch",
        "O ponto de encontro da turma" => "Where we all hang out",
        "Praia no sábado" => "Beach on Saturday",
        "Bora correr hoje?" => "Race tonight?",
        "Já tô na sala!" => "I'm in the room!",
        "combinado!" | "Combinado!" => "Sounds good!",
        "Valeu!" => "Thanks!",
        "Cheguei em casa" => "Just got home",
        "8h no posto 6?" => "8 AM at lifeguard station 6?",
        "Até amanhã!" => "See you tomorrow!",
        "Consegui liberar a pista nova!" => "I unlocked the new track!",
        "Essa é a da orla?" => "Is that the one by the beach?",
        "Atualizei o jogo. Hoje tem corrida?" => "Updated the game. Are we racing tonight?",
        "Quem topa jogar hoje?" => "Who's up for a game?",
        "Eu! Só preciso terminar uma coisa aqui." => "Me! Just wrapping something up.",
        "A sala tá aberta, é só entrar." => "The room's open, hop in.",
        "Olha só a pista que eu liberei!" => "Look at the track I unlocked!",
        "@Ian, quero ver essa curva de novo." => "@Ian, show me that turn again.",
        "A da praia? Quero ver essa curva de novo." => "The beach one? Show me that turn again.",
        "Freia depois da placa azul!" => "Brake right after the blue sign!",
        "Vou compartilhar a tela." => "I'll share my screen.",
        "Tô vendo!" => "I can see it!",
        "Olha esse pôr do sol 🌅" => "Look at that sunset 🌅",
        "Essa curva é a melhor parte!" => "That turn is the best part!",
        "Mais uma volta?" => "One more lap?",
        "Bora!" => "Let's go!",
        "Hoje tem café na varanda?" => "Coffee out on the porch today?",
        "Levo o bolo! Alguém tem a receita do pão de queijo?" => {
            "I'll bring cake! Anyone have the cheese bread recipe?"
        }
        "Tá na mão." => "Here you go.",
        "Passo aí às seis. Levo o café." => "I'll be there at six with coffee.",
        "Turma da laje" => "Rooftop Crew",
        "Trilhas" => "Trails",
        "Som" => "Music",
        "Café das seis" => "Coffee at Six",
        "Corridas, jogos e conversa no fim do dia." => "Racing, games and a chat after work.",
        "Café, praia e corrida de sábado. 🏁" => "Coffee, the beach and Saturday races. 🏁",
        "Beatriz Santos de Albuquerque e Oliveira · Design, fotografia e direção de arte" => {
            "Beatriz Santos de Albuquerque e Oliveira · Design, photography and art direction"
        }
        "Traçado.pdf" => "Track layout.pdf",
        "Pão de queijo.pdf" => "Brazilian cheese bread.pdf",
        "voz.wav" => "voice.wav",
        "Quintal" => "Backyard",
        "Vôlei de domingo" => "Sunday volleyball",
        "Clube do Livro" => "Book club",
        "Notas da partida" => "Race notes",
        "Tela 1 · Principal" => "Screen 1 · Main",
        "Tela 2" => "Screen 2",
        "Melhoramos a leitura do chat durante transmissões e corrigimos a seleção de janelas." => {
            "Chat is easier to read during streams. We also fixed window selection."
        }
        "Já viu a nova pista?" => "Seen the new track yet?",
        "Encontro às 19h na garagem." => "Let's meet in the garage at 7 PM.",
        "Apaguei o endereço antigo?" => "Did I delete the old address?",
        "**Bora correr?**" => "**Up for a race?**",
        "Mais detalhes em https://matrix.org" => "More details at https://matrix.org",
        "Veja [o site](https://matrix.org) ou matrix:u/ana:matrix.org" => {
            "Visit [the website](https://matrix.org) or matrix:u/ana:matrix.org"
        }
        "## Corrida de sábado\n\n> A largada mudou para as 19h." => {
            "## Saturday race\n\n> The start moved to 7 PM."
        }
        "Lembrei de uma coisa!" => "That reminds me!",
        "O ponto de encontro mudou. A gente vai sair da praça, passar pela orla e subir pela primeira rua depois do mercado. De lá dá para ver a curva inteira." => {
            "The meeting point changed. We'll start in the square, walk along the beach and turn up the first street after the market. You can see the entire bend from there."
        }
        "Quem chegar mais tarde pode ir direto para o terraço." => {
            "If you're running late, head straight to the rooftop."
        }
        "O nome do arquivo ficou enorme: CurvaDoSol_VersaoFinalDaEquipeDeFilmagemDaOrlaSemCortes_2026_12_26_Tomada009_ComComentarios" => {
            "The file name is huge! CurvaDoSol_FinalVersionFromTheWaterfrontFilmCrewUncut_2026_12_26_Take009_WithCommentary"
        }
        "Perfeito, vou levar a câmera." => "Perfect, I'll bring the camera.",
        "Alguém consegue levar um tripé?" => "Can anyone bring a tripod?",
        "Vocês viram a atualização?" => "Did you see the update?",
        "Chegou a pista da praia!" => "The beach track is out!",
        "A gente pode testar hoje." => "We can try it out today.",
        "Vou chamar o pessoal." => "I'll invite everyone.",
        "Tô dentro." => "Count me in.",
        "Já entrei na sala." => "I'm already in the room.",
        "Tudo pronto pro treino?" => "All set for practice?",
        "Quase! Vou buscar o controle." => "Almost! Getting my controller.",
        "Temos até as oito." => "We've got until eight.",
        "Já volto!" => "Be right back!",
        "A pista já abriu?" => "Is the track open?",
        "Já! A largada é na orla." => "Yep! The race starts on the waterfront.",
        "Qual é a primeira curva?" => "What's the first turn?",
        "Treino de sábado · Curva do Sol" => "Saturday practice · Curva do Sol",
        "Vou testar o carro novo." => "I'll try out the new car.",
        "Avisa quando entrar!" => "Let me know when you get in!",
        "Já estou na sala." => "I'm in the room now.",
        "Bom treino!" => "Have a good practice!",
        "Nos vemos na pista." => "See you on the track.",
        "Vou chamar a Yumi." => "I'll invite Yumi.",
        "Entrei também." => "I'm here too.",
        _ => text,
    }
}
