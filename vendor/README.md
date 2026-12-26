# Bibliotecas modificadas

## gpui_platform_web

Cópia de [gpui_platform_web 0.3.0](https://crates.io/crates/gpui_platform_web/0.3.0)
(<https://github.com/zed-industries/gpui>, Apache-2.0), ligada por `[patch.crates-io]`.

No navegador o GPUI só conhece as fontes embutidas. A biblioteca já desenha com as fontes do sistema,
pelo Canvas, alguns emojis; aqui isso vale para tudo que faltar nas fontes: CJK, árabe, hebraico,
tailandês, símbolos e qualquer sequência de emoji. Os trechos mudados estão marcados com `Salve:`, em
`src/canvas_fallback.rs` e `src/run_replacements.rs`.

Limite: nas escritas ligadas (árabe, devanágari etc.) a palavra é um desenho só, então o cursor anda
por palavra e ela não quebra no meio.

Ao atualizar o GPUI, confira se a versão nova já faz isso e apague a cópia; senão, copie-a de novo e
reaplique os trechos marcados.
