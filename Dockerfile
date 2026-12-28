# Compila o servidor e entrega uma imagem pequena só com o binário.
FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
RUN cargo build --release -p gestao-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* && useradd --system --uid 10001 gestao
COPY --from=build /src/target/release/gestao-server /usr/local/bin/gestao-server
COPY web /usr/local/share/gestao-web
USER gestao
ENV PORT=8080 WEB_DIR=/usr/local/share/gestao-web
EXPOSE 8080
CMD ["gestao-server"]
