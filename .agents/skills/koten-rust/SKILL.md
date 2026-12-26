---
name: koten-rust
description: Use ao escrever, refatorar ou revisar Rust.
---

# Rust na Koten Jogos

- **Posse e `.clone()`.** Para leitura, prefira `&T`, `&str` e `&[T]`. Passe pequenos `Copy` por valor. Mova dados que a origem dispensou. Antes de clonar para satisfazer o compilador, tente encurtar o empréstimo. Clonar `Vec<T>` clona cada elemento. `Arc::clone` compartilha os dados e incrementa o contador atômico. Aceite cópias necessárias ou baratas que simplifiquem o código.
- **Quadros e ticks.** Reutilize buffers. Evite clones profundos, alocações repetidas e `.collect()` intermediários. Filtre antes de `.cloned()`. Compare o mesmo cenário em perfil otimizado antes e depois da mudança.
- **Estados.** Modele estados exclusivos com `enum`. Nas regras do jogo, trate cada variante em `match` exaustivo. Agrupe casos com `|`. Use `_` só se variantes futuras também devam receber esse tratamento. Para enums externos `#[non_exhaustive]`, trate explicitamente os casos conhecidos e preveja uma saída segura para os demais.
- **Erros.** Use `Option` para ausência esperada e `Result` com `?` para falhas recuperáveis. Reutilize erros existentes quando bastarem. Prefira `thiserror` para erros tipados da engine e bibliotecas, e `anyhow` para acrescentar contexto em executáveis e ferramentas. Preserve a causa e identifique o recurso afetado.
- **Entradas e Luau.** Converta dados de rede, arquivos e scripts em tipos validados na entrada. Evite `unwrap()` e `expect()` em falhas externas. Valide IDs antes de acessar recursos, inclusive após recargas. Exponha operações em lote. Se a recarga falhar, preserve a versão funcional.
- **Concorrência.** Prefira um dono por estado mutável. Considere canais para transferir trabalho. `Arc` sozinho não sincroniza mutações. Solte travas antes de chamar scripts ou suspender com `.await`.
- **APIs.** Restrinja `pub`, diferencie IDs com tipos próprios e documente contratos e erros públicos com `///`. Introduza traits por necessidade. Ao escolher genéricos ou `dyn Trait`, pese compilação, tamanho do binário e desempenho.
- **Segurança.** Prefira Rust seguro. Isole `unsafe` indispensável em APIs seguras. Justifique cada bloco ou implementação com `// SAFETY:`. Documente as obrigações do chamador em `# Safety` nas funções públicas inseguras.
- **Verificação.** Use `rustfmt`, `cargo check`, Clippy e testes focados na mudança. Teste comportamentos, inclusive falhas como uma recarga inválida. Revise `redundant_clone`, `needless_collect` e `large_enum_variant`. Justifique exceções locais com `#[expect(...)]`. Para mudanças só de conteúdo, confira o cenário sem chamar Cargo.
