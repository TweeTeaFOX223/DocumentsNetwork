FROM rust:1-slim-trixie AS build
WORKDIR /src/app
COPY app/ ./
COPY client/ ../client/
COPY LICENSE ../
RUN cargo build --release --locked

FROM debian:trixie-slim
COPY --from=build /src/app/target/release/documents-network /usr/local/bin/
EXPOSE 3000
ENTRYPOINT ["documents-network", "--host", "0.0.0.0", "--no-open", "--data", "/data"]
