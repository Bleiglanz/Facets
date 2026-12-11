# Facets: one image with the server binary (static assets and migrations embedded).
# Build from the repository root:  docker build -f deploy/Dockerfile -t facets .

# --- 1. Front end: type-check and bundle web/ into static/dist ---------------------------
FROM docker.io/library/node:24-trixie-slim AS web
WORKDIR /src
COPY package.json package-lock.json tsconfig.json ./
RUN npm ci --no-audit --no-fund
COPY web ./web
RUN npm run build

# --- 2. Server: release binary --------------------------------------------------------
FROM docker.io/library/rust:1-slim-trixie AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
# A workspace member (the load-test tool); not built here, but the manifest names it.
COPY tools ./tools
COPY sql ./sql
COPY web/icons ./web/icons
COPY --from=web /src/static/dist ./static/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/facets /usr/local/bin/facets

# --- 3. Runtime -----------------------------------------------------------------------
FROM docker.io/library/debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin facets \
 && install -d -o facets -g facets -m 0750 /var/lib/facets/files
COPY --from=server /usr/local/bin/facets /usr/local/bin/facets
USER facets
ENV BIND_ADDR=0.0.0.0:8080 LOG_FORMAT=json FILES_DIR=/var/lib/facets/files
# Uploaded files: mount a volume here and back it up together with the database.
VOLUME /var/lib/facets/files
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8080/healthz || exit 1
STOPSIGNAL SIGTERM
ENTRYPOINT ["facets"]
CMD ["serve"]
