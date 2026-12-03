ARG BUILD_FROM=debian:bookworm-slim
FROM ${BUILD_FROM}

# Minimal runtime libs required by llama-server (OpenMP / C++ stdlib) + jq to
# read Home Assistant's /data/options.json. The USBuddy runtime binary and
# llama-server itself live on the mounted USBuddy USB stick.
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates \
      jq \
      libgomp1 \
      libstdc++6 \
    && rm -rf /var/lib/apt/lists/*

COPY run.sh /run.sh
RUN chmod +x /run.sh

CMD ["/run.sh"]
