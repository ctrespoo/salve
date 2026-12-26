# Publicação

## Uma vez

1. Entre no registry: `wslc login registry-joguin.k8n.app`.
2. Copie `deploy\release.env.example` para `deploy\release.env` e preencha `SALVE_IMAGE` e
   `SALVE_PUBLIC_URL`. O endereço fica gravado no aplicativo do Windows: confirme o domínio antes de
   distribuir o instalador. Enquanto o arquivo tiver o texto `A CONFIRMAR`, o script avisa.

## A cada versão

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1
```

| Opção | Efeito |
| --- | --- |
| `-NoPush` | Faz tudo, menos enviar ao registry. |
| `-SkipTests` | Pula rustfmt, clippy e testes. |
| `-AllowDirty` | Aceita alterações fora de um commit; a tag ganha `-dirty`. |

O script confere o ambiente e o login, roda o `setup.ps1`, testa, compila a Web e o Windows, gera o
instalador e o feed assinado em `dist\releases`, monta a imagem, sobe um contêiner para conferi-la e
envia as tags `aaaa.MM.dd-HHmm-<commit>` e `latest`. Qualquer falha encerra com código 1.

A versão do aplicativo vem do relógio em UTC (`ano.mêsdia.horaminuto`), sempre crescente. Ela entra no
`Cargo.toml` só durante a compilação; não edite `Cargo.toml` nem `Cargo.lock` enquanto o script roda.

Em um repositório ainda sem commit, a tag leva `semcommit`.

## Chave de atualização

Na primeira publicação o script cria `deploy\keys\update.key` e `update.pub`, fora do git. Antes de
criar, ele confirma que o registry não tem a tag `latest`: se já houver imagem publicada, ou se o
registry não responder, ele para em vez de gerar outra chave.

**Guarde uma cópia da pasta fora deste computador.** Sem a chave privada, as instalações existentes
nunca mais recebem atualização. Com `SALVE_UPDATE_KEY_PASSWORD` definida na primeira execução, a
chave é cifrada; a variável passa a ser necessária em todas as publicações.

## Versões anteriores

`dist\releases` guarda os pacotes usados para gerar os deltas. Se a pasta estiver vazia, o script
baixa de `SALVE_PUBLIC_URL` o último pacote, conferindo a assinatura do feed e o SHA-256. Se já houver
publicação e a chave não estiver em `deploy\keys`, ou se ela for outra, o script para.

A imagem leva o instalador, o feed, o último pacote completo e até 10 deltas.

## Servidor

`deploy/docker-compose.yml` só consome a imagem. O proxy reverso cuida do HTTPS e do domínio e
encaminha para a porta 8080 do serviço `site`; ele precisa preservar `Range` e `Content-Encoding`.

```sh
SALVE_IMAGE=registry-joguin.k8n.app/salve docker compose -f deploy/docker-compose.yml up -d --wait
```

`SALVE_TAG` fixa uma versão (o padrão é `latest`). Voltar a imagem não rebaixa quem já atualizou: para
corrigir o aplicativo, publique uma versão nova.

Para experimentar na própria máquina, acrescente `deploy/compose.local.yml` e use
<http://localhost:8080>.

## Rotas do site

| Rota | Conteúdo | Cache |
| --- | --- | --- |
| Páginas e rotas do aplicativo | `index.html` e `oauth.html` | `no-store` |
| `/assets/<versão>/` | WebAssembly e JavaScript da versão | imutável |
| `/releases/` | Instalador, feed assinado e pacotes | pacotes imutáveis |
| `/download/windows` | Redireciona para o instalador | revalidado |
| `/healthz` | `ok` | |

O instalador ainda não tem assinatura de código: o Windows mostra o aviso do SmartScreen
(**Mais informações → Executar assim mesmo**).
