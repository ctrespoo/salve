# Imagem do site. O contexto é montado por scripts/release.ps1 em dist/context:
#   Cargo.toml e Cargo.lock (workspace só com o servidor), services/site, web/ e releases/.
FROM rust:1.100-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY services/site services/site
RUN cargo build --release --package salve-site

FROM scratch
COPY --from=build /src/target/release/salve-site /salve-site
COPY web /srv/web
COPY releases /srv/releases
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=3s --retries=8 CMD ["/salve-site", "health"]
ENTRYPOINT ["/salve-site"]
