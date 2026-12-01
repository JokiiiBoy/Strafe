# Container for a STRAFE dedicated server.
#
# Build the binary first (Rust-Engine is a private git dependency, so build
# where your git credentials are available):
#   cargo build --release --no-default-features
# Then:
#   docker build -f deploy/Dockerfile -t strafe-server .
#   docker run -d --name strafe -p 27015:27015/udp \
#       -v $PWD/deploy/server.cfg:/opt/strafe/server.cfg strafe-server
FROM debian:bookworm-slim
RUN useradd --system --no-create-home strafe
WORKDIR /opt/strafe
COPY target/release/strafe /opt/strafe/strafe
COPY deploy/server.cfg /opt/strafe/server.cfg
COPY maps /opt/strafe/maps
COPY plugins /opt/strafe/plugins
USER strafe
EXPOSE 27015/udp
ENTRYPOINT ["/opt/strafe/strafe", "--server", "--config", "/opt/strafe/server.cfg"]
