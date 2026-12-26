# Arquitetura

Um monorepo Rust: a mesma interface e o mesmo núcleo no Windows e na Web, com espaço para Android e iOS.

```text
apps/desktop   apps/web          cascas: entrada do processo e a Platform de cada sistema
      \          /
   salve-ui ── salve-i18n        interface GPUI e textos (português e inglês)
        |
   salve-api                     contrato: Command, Event, Backend, Platform
        |
   salve-core ── salve-calls     Matrix (matrix-rust-sdk) e mídia (LiveKit)
```

| Caminho | Papel |
| --- | --- |
| `crates/salve-api` | Só dados e traits. Nenhum tipo de GPUI, Matrix ou LiveKit atravessa a fronteira. |
| `crates/salve-core` | Implementa `Backend`: contas, salas, mensagens e a sinalização das chamadas. |
| `crates/salve-calls` | Motor de mídia: nativo no Windows; `livekit-client` por uma ponte na Web. |
| `crates/salve-ui` | Telas. Recebe uma `Platform` e um `Connected`; não conhece Matrix. |
| `crates/salve-update` | Atualização do Windows: Velopack com feed assinado (minisign). |
| `services/site` | Servidor estático do aplicativo Web, do instalador e do feed. Não guarda dados de usuários. |
| `xtask` | Chaves, assinatura, compressão e poda das publicações. |
| `design` | Direção visual, fontes, ícones, sons e suas licenças. |
| `deploy`, `scripts` | Imagem, Compose e o comando de publicação. |

## Como as partes conversam

A interface envia `Command`s ao `Backend` e desenha os retratos recebidos como `Event`s; todo pedido
termina em um `Event::Finished`. O que muda entre sistemas (arquivos, sons, avisos, gravação,
preferências, atualização) passa pela trait `Platform`.

No Windows o núcleo roda em uma thread própria. Na Web tudo roda na thread da página, sem
`SharedArrayBuffer`; por isso o site não precisa de COOP/COEP e o login pode abrir o provedor em
outra aba.

As contas, as mensagens e as chamadas vivem no provedor Matrix de cada pessoa. O Salve não opera
servidor próprio de mensagens: o único serviço deste repositório entrega arquivos.

## Versão móvel

Android e iOS entram como novas cascas em `apps/`, cada uma com sua `Platform`, reaproveitando
`salve-api`, `salve-core`, `salve-ui` e `salve-i18n`. Pontos a resolver antes:

- O GPUI tem base para iOS, mas não para Android: é o maior risco.
- `salve-calls` precisa de motores móveis (captura, áudio em segundo plano, tela).
- Chamadas e avisos com a tela bloqueada exigem serviços do sistema e provavelmente um servidor de
  notificações.
- A atualização fica por conta das lojas: `Platform::updater` devolve `None`.
